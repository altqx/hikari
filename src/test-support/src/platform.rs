use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{
    Action, ActivityGuard, AnyWindowHandle, BackgroundExecutor, Bounds, Capslock, ClipboardItem,
    CursorStyle, DevicePixels, DispatchEventResult, ForegroundExecutor, GpuSpecs, Keymap, Menu,
    MenuItem, Modifiers, PathPromptOptions, Pixels, Platform, PlatformAtlas, PlatformDisplay,
    PlatformInfo, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTextSystem, PlatformWindow, Point, PromptButton, PromptLevel,
    RequestFrameOptions, Result, Scene, Size, Task, ThermalState, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowParams, WindowVisibility,
};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffscreenFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl OffscreenFrame {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(
            x < self.width && y < self.height,
            "pixel ({x}, {y}) out of bounds for {}x{}",
            self.width,
            self.height
        );
        let idx = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[idx],
            self.rgba[idx + 1],
            self.rgba[idx + 2],
            self.rgba[idx + 3],
        ]
    }
}

pub(crate) type RequestFrameCallback = Box<dyn FnMut(RequestFrameOptions)>;

pub(crate) struct CaptureSlot {
    pub last_frame: RefCell<Option<OffscreenFrame>>,
    pub last_error: RefCell<Option<String>>,
    pub draw_count: RefCell<usize>,
    pub request_frame: RefCell<Option<RequestFrameCallback>>,
}

impl CaptureSlot {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            last_frame: RefCell::new(None),
            last_error: RefCell::new(None),
            draw_count: RefCell::new(0),
            request_frame: RefCell::new(None),
        })
    }

    pub fn pump_frame(&self) {
        let callback = self.request_frame.borrow_mut().take();
        if let Some(mut cb) = callback {
            cb(RequestFrameOptions {
                require_presentation: true,
                force_render: true,
                ..Default::default()
            });
            *self.request_frame.borrow_mut() = Some(cb);
        }
    }
}

#[cfg(target_os = "linux")]
pub fn render_scene_rgba(scene: &Scene, width: u32, height: u32) -> Result<OffscreenFrame> {
    let mut renderer = gpui_renderer_wgpu::WgpuHeadlessRenderer::new()?;
    let size = Size {
        width: DevicePixels(width as i32),
        height: DevicePixels(height as i32),
    };
    let image = renderer.render_scene_to_image(scene, size)?;
    Ok(OffscreenFrame {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

#[cfg(not(target_os = "linux"))]
pub fn render_scene_rgba(_scene: &Scene, _width: u32, _height: u32) -> Result<OffscreenFrame> {
    Err(gpui::private::anyhow::anyhow!(
        "standalone render_scene_rgba uses WgpuHeadlessRenderer on Linux; use HeadlessApp::capture_frame on this OS"
    ))
}

#[cfg(target_os = "linux")]
struct Backend {
    renderer: RefCell<gpui_renderer_wgpu::WgpuHeadlessRenderer>,
}

#[cfg(target_os = "linux")]
impl Backend {
    fn new(_inner: &dyn PlatformWindow) -> Result<Self> {
        Ok(Self {
            renderer: RefCell::new(gpui_renderer_wgpu::WgpuHeadlessRenderer::new()?),
        })
    }

    fn render(&self, scene: &Scene, size: Size<DevicePixels>) -> Result<OffscreenFrame> {
        let image = self
            .renderer
            .borrow_mut()
            .render_scene_to_image(scene, size)?;
        Ok(OffscreenFrame {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        })
    }
}

#[cfg(target_os = "windows")]
struct Backend {
    renderer: RefCell<gpui_renderer_d3d11::D3D11Renderer>,
}

#[cfg(target_os = "windows")]
impl Backend {
    fn new(inner: &dyn PlatformWindow) -> Result<Self> {
        let raw_hwnd = inner.get_raw_handle().0;
        let font_params = gpui_renderer_d3d11::FontRenderingParams {
            gamma_ratios: [0.0; 4],
            grayscale_enhanced_contrast: 1.0,
            subpixel_enhanced_contrast: 0.5,
            is_bgr: false,
        };
        // WindowsWindow already attaches DirectComposition to `raw_hwnd`; disable DirectComposition
        // here so D3D11Renderer creates an offscreen HWND swapchain without colliding on the target.
        let session = gpui_renderer_d3d11::D3D11Session::new(true)?;
        let renderer = session.create_renderer_from_raw_hwnd(raw_hwnd, font_params)?;
        Ok(Self {
            renderer: RefCell::new(renderer),
        })
    }

    fn render(&self, scene: &Scene, size: Size<DevicePixels>) -> Result<OffscreenFrame> {
        let mut renderer = self.renderer.borrow_mut();
        renderer.resize(size);
        let image = renderer.render_to_image(scene, WindowBackgroundAppearance::Opaque)?;
        Ok(OffscreenFrame {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        })
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
struct Backend;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
impl Backend {
    fn new(_inner: &dyn PlatformWindow) -> Result<Self> {
        Ok(Self)
    }

    fn render(&self, _scene: &Scene, _size: Size<DevicePixels>) -> Result<OffscreenFrame> {
        Err(gpui::private::anyhow::anyhow!(
            "offscreen readback is implemented on Linux and Windows"
        ))
    }
}

struct OffscreenWindow {
    inner: Box<dyn PlatformWindow>,
    bounds: Cell<Bounds<Pixels>>,
    backend: Option<Backend>,
    capture: Rc<CaptureSlot>,
}

impl HasWindowHandle for OffscreenWindow {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        self.inner.window_handle()
    }
}

impl HasDisplayHandle for OffscreenWindow {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        self.inner.display_handle()
    }
}

impl PlatformWindow for OffscreenWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }
    fn is_maximized(&self) -> bool {
        self.inner.is_maximized()
    }
    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.bounds.get())
    }
    fn content_size(&self) -> Size<Pixels> {
        self.bounds.get().size
    }
    fn resize(&mut self, size: Size<Pixels>) {
        let mut bounds = self.bounds.get();
        bounds.size = size;
        self.bounds.set(bounds);
        self.inner.resize(size);
    }
    fn scale_factor(&self) -> f32 {
        1.0
    }
    fn appearance(&self) -> WindowAppearance {
        self.inner.appearance()
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.inner.display()
    }
    fn mouse_position(&self) -> Point<Pixels> {
        self.inner.mouse_position()
    }
    fn modifiers(&self) -> Modifiers {
        self.inner.modifiers()
    }
    fn capslock(&self) -> Capslock {
        self.inner.capslock()
    }
    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.inner.set_input_handler(input_handler);
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.inner.take_input_handler()
    }
    fn prompt(
        &self,
        level: PromptLevel,
        msg: &str,
        detail: Option<&str>,
        answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        self.inner.prompt(level, msg, detail, answers)
    }
    fn activate(&self) {
        self.inner.activate();
    }
    fn is_active(&self) -> bool {
        self.inner.is_active()
    }
    fn visibility(&self) -> WindowVisibility {
        WindowVisibility::Visible
    }
    fn is_hovered(&self) -> bool {
        self.inner.is_hovered()
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.inner.background_appearance()
    }
    fn set_title(&mut self, title: &str) {
        self.inner.set_title(title);
    }
    fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        self.inner.set_background_appearance(background_appearance);
    }
    fn minimize(&self) {
        self.inner.minimize();
    }
    fn zoom(&self) {
        self.inner.zoom();
    }
    fn toggle_fullscreen(&self) {
        self.inner.toggle_fullscreen();
    }
    fn is_fullscreen(&self) -> bool {
        self.inner.is_fullscreen()
    }
    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        *self.capture.request_frame.borrow_mut() = Some(callback);
    }
    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.inner.on_input(callback);
    }
    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.inner.on_active_status_change(callback);
    }
    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.inner.on_visibility_change(callback);
    }
    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.inner.on_hover_status_change(callback);
    }
    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.inner.on_resize(callback);
    }
    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_moved(callback);
    }
    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_display_changed(callback);
    }
    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.inner.on_should_close(callback);
    }
    fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
        self.inner.on_hit_test_window_control(callback);
    }
    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.inner.on_close(callback);
    }
    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_appearance_changed(callback);
    }
    fn draw(&self, scene: &Scene) {
        *self.capture.draw_count.borrow_mut() += 1;
        let logical = self.content_size();
        let scale = self.scale_factor();
        let device_size = Size {
            width: DevicePixels((f32::from(logical.width) * scale).round().max(1.0) as i32),
            height: DevicePixels((f32::from(logical.height) * scale).round().max(1.0) as i32),
        };
        if let Some(backend) = &self.backend {
            match backend.render(scene, device_size) {
                Ok(frame) => {
                    *self.capture.last_frame.borrow_mut() = Some(frame);
                    *self.capture.last_error.borrow_mut() = None;
                }
                Err(err) => {
                    *self.capture.last_error.borrow_mut() = Some(format!("{err:#}"));
                }
            }
        } else {
            self.inner.draw(scene);
        }
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        #[cfg(target_os = "windows")]
        if let Some(backend) = &self.backend {
            return backend.renderer.borrow().sprite_atlas();
        }
        self.inner.sprite_atlas()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        self.inner.is_subpixel_rendering_supported()
    }
    #[cfg(target_os = "windows")]
    fn get_raw_handle(&self) -> windows::Win32::Foundation::HWND {
        self.inner.get_raw_handle()
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.inner.gpu_specs()
    }
    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        self.inner.update_ime_position(bounds);
    }
}

pub(crate) struct OffscreenPlatform {
    inner: Rc<dyn Platform>,
    capture: Rc<CaptureSlot>,
    enable_readback: bool,
}

impl OffscreenPlatform {
    pub fn new(capture: Rc<CaptureSlot>, enable_readback: bool) -> Self {
        #[cfg(target_os = "windows")]
        let headless_platform = false;
        #[cfg(not(target_os = "windows"))]
        let headless_platform = true;

        Self {
            inner: gpui_platform::current_platform(headless_platform),
            capture,
            enable_readback,
        }
    }
}

impl Platform for OffscreenPlatform {
    fn platform_info(&self) -> PlatformInfo {
        self.inner.platform_info()
    }
    fn background_executor(&self) -> BackgroundExecutor {
        self.inner.background_executor()
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.inner.foreground_executor()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.inner.text_system()
    }
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        self.inner.run(on_finish_launching);
    }
    fn quit(&self) {
        self.inner.quit();
    }
    fn restart(&self, binary_path: Option<PathBuf>, arguments: Vec<OsString>) {
        self.inner.restart(binary_path, arguments);
    }
    fn activate(&self, ignoring_other_apps: bool) {
        self.inner.activate(ignoring_other_apps);
    }
    fn hide(&self) {
        self.inner.hide();
    }
    fn hide_other_apps(&self) {
        self.inner.hide_other_apps();
    }
    fn unhide_other_apps(&self) {
        self.inner.unhide_other_apps();
    }
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        self.inner.displays()
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.inner.primary_display()
    }
    fn on_displays_changed(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_displays_changed(callback);
    }
    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.inner.active_window()
    }
    fn open_window(
        &self,
        handle: AnyWindowHandle,
        options: WindowParams,
    ) -> Result<Box<dyn PlatformWindow>> {
        let requested_bounds = options.bounds;
        let mut inner = self.inner.open_window(handle, options)?;
        inner.resize(requested_bounds.size);
        let backend = if self.enable_readback {
            match Backend::new(inner.as_ref()) {
                Ok(b) => Some(b),
                Err(err) => {
                    *self.capture.last_error.borrow_mut() = Some(format!("{err:#}"));
                    None
                }
            }
        } else {
            None
        };
        Ok(Box::new(OffscreenWindow {
            inner,
            bounds: Cell::new(requested_bounds),
            backend,
            capture: Rc::clone(&self.capture),
        }))
    }
    fn window_appearance(&self) -> WindowAppearance {
        self.inner.window_appearance()
    }
    fn open_url(&self, url: &str) {
        self.inner.open_url(url);
    }
    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        self.inner.on_open_urls(callback);
    }
    fn register_url_scheme(&self, url: &str) -> Task<Result<()>> {
        self.inner.register_url_scheme(url)
    }
    fn prompt_for_paths(
        &self,
        options: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        self.inner.prompt_for_paths(options)
    }
    fn prompt_for_new_path(
        &self,
        directory: &Path,
        suggested_name: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        self.inner.prompt_for_new_path(directory, suggested_name)
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        self.inner.can_select_mixed_files_and_dirs()
    }
    fn reveal_path(&self, path: &Path) {
        self.inner.reveal_path(path);
    }
    fn open_with_system(&self, path: &Path) {
        self.inner.open_with_system(path);
    }
    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        self.inner.on_quit(callback);
    }
    fn on_reopen(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_reopen(callback);
    }
    fn on_system_sleep(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_system_sleep(callback);
    }
    fn on_system_wake(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_system_wake(callback);
    }
    fn set_menus(&self, menus: Vec<Menu>, keymap: &Keymap) {
        self.inner.set_menus(menus, keymap);
    }
    fn set_dock_menu(&self, menu: Vec<MenuItem>, keymap: &Keymap) {
        self.inner.set_dock_menu(menu, keymap);
    }
    fn on_app_menu_action(&self, callback: Box<dyn FnMut(&dyn Action)>) {
        self.inner.on_app_menu_action(callback);
    }
    fn on_will_open_app_menu(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_will_open_app_menu(callback);
    }
    fn on_validate_app_menu_command(&self, callback: Box<dyn FnMut(&dyn Action) -> bool>) {
        self.inner.on_validate_app_menu_command(callback);
    }
    fn thermal_state(&self) -> ThermalState {
        self.inner.thermal_state()
    }
    fn on_thermal_state_change(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_thermal_state_change(callback);
    }
    fn prevent_idle_sleep(&self, reason: &str) -> Task<Result<ActivityGuard>> {
        self.inner.prevent_idle_sleep(reason)
    }
    fn app_path(&self) -> Result<PathBuf> {
        self.inner.app_path()
    }
    fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf> {
        self.inner.path_for_auxiliary_executable(name)
    }
    fn set_cursor_style(&self, style: CursorStyle) {
        self.inner.set_cursor_style(style);
    }
    fn hide_cursor_until_mouse_moves(&self) {
        self.inner.hide_cursor_until_mouse_moves();
    }
    fn is_cursor_visible(&self) -> bool {
        self.inner.is_cursor_visible()
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        self.inner.should_auto_hide_scrollbars()
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.inner.read_from_clipboard()
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        self.inner.write_to_clipboard(item);
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        self.inner.read_from_primary()
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, item: ClipboardItem) {
        self.inner.write_to_primary(item);
    }
    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        self.inner.read_from_find_pasteboard()
    }
    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, item: ClipboardItem) {
        self.inner.write_to_find_pasteboard(item);
    }
    fn write_credentials(&self, url: &str, username: &str, password: &[u8]) -> Task<Result<()>> {
        self.inner.write_credentials(url, username, password)
    }
    fn read_credentials(&self, url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        self.inner.read_credentials(url)
    }
    fn delete_credentials(&self, url: &str) -> Task<Result<()>> {
        self.inner.delete_credentials(url)
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        self.inner.keyboard_layout()
    }
    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        self.inner.keyboard_mapper()
    }
    fn on_keyboard_layout_change(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_keyboard_layout_change(callback);
    }
}
