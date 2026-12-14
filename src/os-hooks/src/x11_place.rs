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
