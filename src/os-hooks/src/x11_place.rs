/// Moves the mapped top-level X11 `window` so its client area is at `x`, `y` with `width` by
/// `height`, in physical pixels. The window keeps its other size hints.
#[cfg(target_os = "linux")]
pub fn place_x11_window(
    window: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), String> {
    use x11rb::properties::{WmSizeHints, WmSizeHintsSpecification};
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt as _, Gravity};

    let (conn, _) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let mut hints = WmSizeHints::get_normal_hints(&conn, window)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?
        .unwrap_or_else(WmSizeHints::new);
    hints.position = Some((WmSizeHintsSpecification::UserSpecified, x, y));
    hints.size = Some((WmSizeHintsSpecification::UserSpecified, width, height));
    // Static gravity makes the window manager read the position as the client's, not its frame's.
    hints.win_gravity = Some(Gravity::STATIC);
    hints
        .set_normal_hints(&conn, window)
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| e.to_string())?;
    let width = u32::try_from(width).map_err(|e| e.to_string())?;
    let height = u32::try_from(height).map_err(|e| e.to_string())?;
    conn.configure_window(
        window,
        &ConfigureWindowAux::new()
            .x(x)
            .y(y)
            .width(width)
            .height(height),
    )
    .map_err(|e| e.to_string())?
    // The server can drop requests from a client that hangs up unsynced, so wait for its reply.
    .check()
    .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn display() -> Result<&'static (x11rb::rust_connection::RustConnection, u32), String> {
    use std::sync::OnceLock;
    use x11rb::connection::Connection as _;

    static DISPLAY: OnceLock<Option<(x11rb::rust_connection::RustConnection, u32)>> =
        OnceLock::new();
    DISPLAY
        .get_or_init(|| {
            let (conn, screen) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            Some((conn, root))
        })
        .as_ref()
        .ok_or_else(|| "no X11 display".to_owned())
}

/// Where the client area of the top-level X11 `window` is on the root window, in physical pixels.
#[cfg(target_os = "linux")]
pub fn x11_client_origin(window: u32) -> Result<(i32, i32), String> {
    use x11rb::protocol::xproto::ConnectionExt as _;

    let (conn, root) = display()?;
    let reply = conn
        .translate_coordinates(window, *root, 0, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    Ok((reply.dst_x.into(), reply.dst_y.into()))
}

/// Asks the window manager to maximise or restore the mapped top-level X11 `window`.
#[cfg(target_os = "linux")]
pub fn x11_set_maximized(window: u32, maximized: bool) -> Result<(), String> {
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt as _, EventMask};

    let (conn, root) = display()?;
    let atom = |name: &[u8]| -> Result<u32, String> {
        Ok(conn
            .intern_atom(false, name)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .atom)
    };
    let event = ClientMessageEvent::new(
        32,
        window,
        atom(b"_NET_WM_STATE")?,
        [
            u32::from(maximized),
            atom(b"_NET_WM_STATE_MAXIMIZED_VERT")?,
            atom(b"_NET_WM_STATE_MAXIMIZED_HORZ")?,
            1,
            0,
        ],
    );
    conn.send_event(
        false,
        *root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )
    .map_err(|e| e.to_string())?
    .check()
    .map_err(|e| e.to_string())
}

/// An X11 rectangle as `(x, y, width, height)` in physical pixels.
pub type X11Rect = (i32, i32, i32, i32);

/// The RandR monitors of the default X11 screen, primary first, with the root window's width.
#[cfg(target_os = "linux")]
pub fn x11_monitors() -> Result<(Vec<X11Rect>, i32), String> {
    use x11rb::protocol::randr::ConnectionExt as _;
    use x11rb::protocol::xproto::ConnectionExt as _;

    let (conn, root) = display()?;
    let root_width = conn
        .get_geometry(*root)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?
        .width;
    let mut monitors = conn
        .randr_get_monitors(*root, true)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?
        .monitors;
    monitors.sort_by_key(|m| !m.primary);
    let rects = monitors
        .iter()
        .map(|m| (m.x.into(), m.y.into(), m.width.into(), m.height.into()))
        .collect();
    Ok((rects, root_width.into()))
}

#[cfg(not(target_os = "linux"))]
pub fn place_x11_window(
    _window: u32,
    _x: i32,
    _y: i32,
    _width: i32,
    _height: i32,
) -> Result<(), String> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn x11_client_origin(_window: u32) -> Result<(i32, i32), String> {
    Err("no X11 display".into())
}

#[cfg(not(target_os = "linux"))]
pub fn x11_monitors() -> Result<(Vec<X11Rect>, i32), String> {
    Err("no X11 display".into())
}

#[cfg(not(target_os = "linux"))]
pub fn x11_set_maximized(_window: u32, _maximized: bool) -> Result<(), String> {
    Ok(())
}
