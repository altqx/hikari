/// Every ASS override tag recognized by the 53-tag table, plus `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TagName {
    Iclip,
    Alpha,
    Xbord,
    Ybord,
    Xshad,
    Yshad,
    Clip,
    Bord,
    Shad,
    Blur,
    Fscx,
    Fscy,
    Fade,
    Move,
    Fsp,
    Frx,
    Fry,
    Frz,
    Fax,
    Fay,
    Fad,
    Pos,
    Org,
    Pbo,
    Fs,
    Fr,
    Fn,
    Fe,
    An,
    Be,
    Kf,
    Ko,
    Kt,
    C1,
    C2,
    C3,
    C4,
    A1,
    A2,
    A3,
    A4,
    B,
    I,
    U,
    S,
    A,
    Q,
    P,
    R,
    T,
    K,
    CapitalK,
    C,
    Unknown,
}

/// Coarse value kind used by tag editors, interpolators and layer builders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TagKind {
    Number,
    Colour,
    Alpha,
    Point,
    Rect,
    Transform,
    Drawing,
    Other,
}

impl TagName {
    /// Normalizes aliases (`\c` → `\1c`, `\fr` → `\frz`).
    pub const fn canonical(self) -> Self {
        match self {
            Self::C => Self::C1,
            Self::Fr => Self::Frz,
            other => other,
        }
    }

    /// The written ASS tag name, or `None` for `Unknown`.
    pub const fn as_str(self) -> Option<&'static str> {
        match self {
            Self::Iclip => Some("iclip"),
            Self::Alpha => Some("alpha"),
            Self::Xbord => Some("xbord"),
            Self::Ybord => Some("ybord"),
            Self::Xshad => Some("xshad"),
            Self::Yshad => Some("yshad"),
            Self::Clip => Some("clip"),
            Self::Bord => Some("bord"),
            Self::Shad => Some("shad"),
            Self::Blur => Some("blur"),
            Self::Fscx => Some("fscx"),
            Self::Fscy => Some("fscy"),
            Self::Fade => Some("fade"),
            Self::Move => Some("move"),
            Self::Fsp => Some("fsp"),
            Self::Frx => Some("frx"),
            Self::Fry => Some("fry"),
            Self::Frz => Some("frz"),
            Self::Fax => Some("fax"),
            Self::Fay => Some("fay"),
            Self::Fad => Some("fad"),
            Self::Pos => Some("pos"),
            Self::Org => Some("org"),
            Self::Pbo => Some("pbo"),
            Self::Fs => Some("fs"),
            Self::Fr => Some("fr"),
            Self::Fn => Some("fn"),
            Self::Fe => Some("fe"),
            Self::An => Some("an"),
            Self::Be => Some("be"),
            Self::Kf => Some("kf"),
            Self::Ko => Some("ko"),
            Self::Kt => Some("kt"),
            Self::C1 => Some("1c"),
            Self::C2 => Some("2c"),
            Self::C3 => Some("3c"),
            Self::C4 => Some("4c"),
            Self::A1 => Some("1a"),
            Self::A2 => Some("2a"),
            Self::A3 => Some("3a"),
            Self::A4 => Some("4a"),
            Self::B => Some("b"),
            Self::I => Some("i"),
            Self::U => Some("u"),
            Self::S => Some("s"),
            Self::A => Some("a"),
            Self::Q => Some("q"),
            Self::P => Some("p"),
            Self::R => Some("r"),
            Self::T => Some("t"),
            Self::K => Some("k"),
            Self::CapitalK => Some("K"),
            Self::C => Some("c"),
            Self::Unknown => None,
        }
    }

    /// Coarse value kind of this tag (alias-aware via `canonical`).
    pub const fn kind(self) -> TagKind {
        match self.canonical() {
            Self::Fs
            | Self::Fsp
            | Self::Fscx
            | Self::Fscy
            | Self::Frx
            | Self::Fry
            | Self::Frz
            | Self::Fax
            | Self::Fay
            | Self::Bord
            | Self::Xbord
            | Self::Ybord
            | Self::Shad
            | Self::Xshad
            | Self::Yshad
            | Self::Blur
            | Self::Be => TagKind::Number,
            Self::C1 | Self::C2 | Self::C3 | Self::C4 => TagKind::Colour,
            Self::Alpha | Self::A1 | Self::A2 | Self::A3 | Self::A4 => TagKind::Alpha,
            Self::Pos | Self::Org => TagKind::Point,
            Self::Clip | Self::Iclip => TagKind::Rect,
            Self::T => TagKind::Transform,
            Self::P | Self::Pbo => TagKind::Drawing,
            _ => TagKind::Other,
        }
    }
}

pub(crate) fn match_tag_name(rest: &[u8]) -> (TagName, usize) {
    let Some(&first) = rest.first() else {
        return (TagName::Unknown, 0);
    };
    let known = match first {
        b'1' => match rest.get(1) {
            Some(b'c') => Some((TagName::C1, 2)),
            Some(b'a') => Some((TagName::A1, 2)),
            _ => None,
        },
        b'2' => match rest.get(1) {
            Some(b'c') => Some((TagName::C2, 2)),
            Some(b'a') => Some((TagName::A2, 2)),
            _ => None,
        },
        b'3' => match rest.get(1) {
            Some(b'c') => Some((TagName::C3, 2)),
            Some(b'a') => Some((TagName::A3, 2)),
            _ => None,
        },
        b'4' => match rest.get(1) {
            Some(b'c') => Some((TagName::C4, 2)),
            Some(b'a') => Some((TagName::A4, 2)),
            _ => None,
        },
        b'a' => {
            if rest.starts_with(b"alpha") {
                Some((TagName::Alpha, 5))
            } else if rest.starts_with(b"an") {
                Some((TagName::An, 2))
            } else {
                Some((TagName::A, 1))
            }
        }
        b'b' => {
            if rest.starts_with(b"bord") {
                Some((TagName::Bord, 4))
            } else if rest.starts_with(b"blur") {
                Some((TagName::Blur, 4))
            } else if rest.starts_with(b"be") {
                Some((TagName::Be, 2))
            } else {
                Some((TagName::B, 1))
            }
        }
        b'c' => {
            if rest.starts_with(b"clip") {
                Some((TagName::Clip, 4))
            } else {
                Some((TagName::C, 1))
            }
        }
        b'f' => {
            if rest.starts_with(b"fscx") {
                Some((TagName::Fscx, 4))
            } else if rest.starts_with(b"fscy") {
                Some((TagName::Fscy, 4))
            } else if rest.starts_with(b"fade") {
                Some((TagName::Fade, 4))
            } else if rest.starts_with(b"fsp") {
                Some((TagName::Fsp, 3))
            } else if rest.starts_with(b"frx") {
                Some((TagName::Frx, 3))
            } else if rest.starts_with(b"fry") {
                Some((TagName::Fry, 3))
            } else if rest.starts_with(b"frz") {
                Some((TagName::Frz, 3))
            } else if rest.starts_with(b"fax") {
                Some((TagName::Fax, 3))
            } else if rest.starts_with(b"fay") {
                Some((TagName::Fay, 3))
            } else if rest.starts_with(b"fad") {
                Some((TagName::Fad, 3))
            } else if rest.starts_with(b"fs") {
                Some((TagName::Fs, 2))
            } else if rest.starts_with(b"fr") {
                Some((TagName::Fr, 2))
            } else if rest.starts_with(b"fn") {
                Some((TagName::Fn, 2))
            } else if rest.starts_with(b"fe") {
                Some((TagName::Fe, 2))
            } else {
                None
            }
        }
        b'i' => {
            if rest.starts_with(b"iclip") {
                Some((TagName::Iclip, 5))
            } else {
                Some((TagName::I, 1))
            }
        }
        b'k' => {
            if rest.starts_with(b"kf") {
                Some((TagName::Kf, 2))
            } else if rest.starts_with(b"ko") {
                Some((TagName::Ko, 2))
            } else if rest.starts_with(b"kt") {
                Some((TagName::Kt, 2))
            } else {
                Some((TagName::K, 1))
            }
        }
        b'K' => Some((TagName::CapitalK, 1)),
        b'm' if rest.starts_with(b"move") => Some((TagName::Move, 4)),
        b'o' if rest.starts_with(b"org") => Some((TagName::Org, 3)),
        b'p' => {
            if rest.starts_with(b"pos") {
                Some((TagName::Pos, 3))
            } else if rest.starts_with(b"pbo") {
                Some((TagName::Pbo, 3))
            } else {
                Some((TagName::P, 1))
            }
        }
        b'q' => Some((TagName::Q, 1)),
        b'r' => Some((TagName::R, 1)),
        b's' => {
            if rest.starts_with(b"shad") {
                Some((TagName::Shad, 4))
            } else {
                Some((TagName::S, 1))
            }
        }
        b't' => Some((TagName::T, 1)),
        b'u' => Some((TagName::U, 1)),
        b'x' => {
            if rest.starts_with(b"xbord") {
                Some((TagName::Xbord, 5))
            } else if rest.starts_with(b"xshad") {
                Some((TagName::Xshad, 5))
            } else {
                None
            }
        }
        b'y' => {
            if rest.starts_with(b"ybord") {
                Some((TagName::Ybord, 5))
            } else if rest.starts_with(b"yshad") {
                Some((TagName::Yshad, 5))
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some(hit) = known {
        return hit;
    }
    let len = rest.iter().take_while(|b| b.is_ascii_alphabetic()).count();
    (TagName::Unknown, len)
}
