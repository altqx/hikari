#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowNote {
    pub ftl: &'static str,
    pub args: Vec<String>,
}

impl RowNote {
    pub(crate) fn ftl(ftl: &'static str) -> Self {
        Self {
            ftl,
            args: Vec::new(),
        }
    }

    pub(crate) fn ftl_with(ftl: &'static str, arg: impl ToString) -> Self {
        Self {
            ftl,
            args: vec![arg.to_string()],
        }
    }
}
