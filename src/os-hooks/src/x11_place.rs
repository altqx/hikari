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

/// Where the client area of the top-level X11 `window` is on the root window, in physical pixels.
#[cfg(target_os = "linux")]
pub fn x11_client_origin(window: u32) -> Result<(i32, i32), String> {
    use std::sync::OnceLock;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::ConnectionExt as _;
    use x11rb::rust_connection::RustConnection;

    static DISPLAY: OnceLock<Option<(RustConnection, u32)>> = OnceLock::new();
    let (conn, root) = DISPLAY
        .get_or_init(|| {
            let (conn, screen) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            Some((conn, root))
        })
        .as_ref()
        .ok_or("no X11 display")?;
    let reply = conn
        .translate_coordinates(window, *root, 0, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    Ok((reply.dst_x.into(), reply.dst_y.into()))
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
