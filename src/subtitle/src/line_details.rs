use std::ops::Deref;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStatus {
    Draft,
    Translated,
    Edited,
    Checked,
    Final,
}

impl LineStatus {
    pub const ALL: [Self; 5] = [
        Self::Draft,
        Self::Translated,
        Self::Edited,
        Self::Checked,
        Self::Final,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.as_str() == s)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Translated => "translated",
            Self::Edited => "edited",
            Self::Checked => "checked",
            Self::Final => "final",
        }
    }
}

/// What a `.hss` says about a Line that an ASS Line can't.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineDetails {
    pub speaker: Option<String>,
    pub status: Option<LineStatus>,
    pub forced: bool,
    pub sound: bool,
}

static NO_DETAILS: LineDetails = LineDetails {
    speaker: None,
    status: None,
    forced: false,
    sound: false,
};

/// A Line's [`LineDetails`], which take no room while there are none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldDetails(Option<Box<LineDetails>>);

impl HeldDetails {
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

impl Deref for HeldDetails {
    type Target = LineDetails;

    fn deref(&self) -> &LineDetails {
        self.0.as_deref().unwrap_or(&NO_DETAILS)
    }
}

impl From<LineDetails> for HeldDetails {
    fn from(details: LineDetails) -> Self {
        Self((details != NO_DETAILS).then(|| Box::new(details)))
    }
}

/// A change to [`LineDetails`]; unset fields keep the Line's value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetailsChange {
    pub speaker: Option<Option<String>>,
    pub status: Option<Option<LineStatus>>,
    pub forced: Option<bool>,
    pub sound: Option<bool>,
}

impl DetailsChange {
    /// Names who speaks the Line, on one line; a blank name takes the speaker away.
    pub fn speaker(name: &str) -> Self {
        let name: String = name.chars().filter(|c| !c.is_control()).collect();
        Self {
            speaker: Some((!name.trim().is_empty()).then_some(name)),
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn changes(&self, held: &HeldDetails) -> bool {
        let mut changed = held.clone();
        self.apply(&mut changed);
        changed != *held
    }

    /// The details of a Line that had none.
    pub fn of_none(&self) -> LineDetails {
        let mut held = HeldDetails::default();
        self.apply(&mut held);
        LineDetails::clone(&held)
    }

    pub fn apply(&self, held: &mut HeldDetails) {
        if self.is_empty() {
            return;
        }
        let mut details = LineDetails::clone(held);
        if let Some(speaker) = &self.speaker {
            details.speaker.clone_from(speaker);
        }
        if let Some(status) = self.status {
            details.status = status;
        }
        if let Some(forced) = self.forced {
            details.forced = forced;
        }
        if let Some(sound) = self.sound {
            details.sound = sound;
        }
        *held = details.into();
    }

    pub fn merge(&mut self, later: &Self) {
        if later.speaker.is_some() {
            self.speaker.clone_from(&later.speaker);
        }
        self.status = later.status.or(self.status);
        self.forced = later.forced.or(self.forced);
        self.sound = later.sound.or(self.sound);
    }

    /// Leaves out the fields `other` sets.
    pub fn without(&self, other: &Self) -> Self {
        Self {
            speaker: (self.speaker.clone()).filter(|_| other.speaker.is_none()),
            status: self.status.filter(|_| other.status.is_none()),
            forced: self.forced.filter(|_| other.forced.is_none()),
            sound: self.sound.filter(|_| other.sound.is_none()),
        }
    }
}
