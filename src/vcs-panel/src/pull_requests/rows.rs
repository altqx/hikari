use std::collections::BTreeSet;

use hikari_vcs::hosts::overview::{Overview, PullRequestRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Section {
    ThisBranch,
    Waiting,
    Yours,
    Open,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Self::ThisBranch => "source-control-pr-this-branch",
            Self::Waiting => "source-control-pr-waiting-review",
            Self::Yours => "source-control-pr-yours",
            Self::Open => "source-control-pr-all-open",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Heading {
        section: Section,
        count: usize,
        is_folded: bool,
    },
    PullRequest(Section, u64),
    /// Makes a pull request of the current branch.
    Create,
    ShowMore,
}

/// The same row before and after a new read.
pub(super) type RowKey = (Section, Option<u64>);

impl Row {
    pub fn key(self) -> RowKey {
        match self {
            Self::Heading { section, .. } => (section, None),
            Self::PullRequest(section, number) => (section, Some(number)),
            Self::Create => (Section::ThisBranch, Some(0)),
            Self::ShowMore => (Section::Open, Some(0)),
        }
    }
}

fn matches(row: &PullRequestRow, filter: &str) -> bool {
    let number = row.number.to_string();
    let has = |text: &str| text.to_lowercase().contains(filter);
    has(&row.title) || has(&row.author) || number.starts_with(filter.trim_start_matches('#'))
}

/// The rows of the side bar. `can_create` says whether the current branch could get a pull
/// request.
pub(super) fn rows(
    overview: &Overview,
    folded: &BTreeSet<Section>,
    filter: &str,
    can_create: bool,
) -> Vec<Row> {
    let filter = filter.trim().to_lowercase();
    let shown = |numbers: &[u64]| -> Vec<u64> {
        let is_shown = |number: &&u64| {
            let row = overview.row(**number);
            row.is_some_and(|row| filter.is_empty() || matches(row, &filter))
        };
        numbers.iter().filter(is_shown).copied().collect()
    };
    let of_branch: Vec<u64> = overview.branch.into_iter().collect();
    let offers = can_create && of_branch.is_empty() && filter.is_empty();
    let mut rows = Vec::new();
    for (section, numbers) in [
        (Section::ThisBranch, &of_branch),
        (Section::Waiting, &overview.waiting),
        (Section::Yours, &overview.yours),
        (Section::Open, &overview.open),
    ] {
        let numbers = shown(numbers);
        let offers = offers && section == Section::ThisBranch;
        if numbers.is_empty() && !offers && section != Section::Open {
            continue;
        }
        let is_folded = folded.contains(&section);
        rows.push(Row::Heading {
            section,
            count: numbers.len(),
            is_folded,
        });
        if is_folded {
            continue;
        }
        let requests = numbers.into_iter();
        rows.extend(requests.map(|number| Row::PullRequest(section, number)));
        if offers {
            rows.push(Row::Create);
        }
        if section == Section::Open && overview.has_more {
            rows.push(Row::ShowMore);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use hikari_vcs::hosts::PullRequestState;

    use super::*;

    fn request(number: u64, title: &str, author: &str) -> (u64, PullRequestRow) {
        let row = PullRequestRow {
            number,
            title: title.to_owned(),
            state: PullRequestState::Open,
            author: author.to_owned(),
            url: String::new(),
            created: 0,
            updated: String::new(),
            head_branch: String::new(),
            head_commit: String::new(),
            head_repository: None,
            base_branch: String::new(),
            checks: None,
            review: None,
        };
        (number, row)
    }

    #[test]
    fn sections_hide_when_empty_and_follow_the_filter() {
        let mut overview = Overview {
            rows: [request(42, "Signs", "bo"), request(7, "Karaoke 42", "ana")].into(),
            waiting: vec![42],
            yours: vec![7],
            open: vec![42, 7],
            has_more: true,
            ..Overview::default()
        };
        let heading = |section, count, is_folded| Row::Heading {
            section,
            count,
            is_folded,
        };
        let folded = [Section::Yours].into();
        assert_eq!(
            rows(&overview, &folded, "", true),
            [
                heading(Section::ThisBranch, 0, false),
                Row::Create,
                heading(Section::Waiting, 1, false),
                Row::PullRequest(Section::Waiting, 42),
                heading(Section::Yours, 1, true),
                heading(Section::Open, 2, false),
                Row::PullRequest(Section::Open, 42),
                Row::PullRequest(Section::Open, 7),
                Row::ShowMore,
            ]
        );
        overview.branch = Some(7);
        overview.has_more = false;
        let shown = |filter: &str| {
            let rows = rows(&overview, &BTreeSet::new(), filter, true);
            let number = |row: &Row| match row {
                Row::PullRequest(Section::Open, number) => Some(*number),
                _ => None,
            };
            rows.iter().filter_map(number).collect::<Vec<_>>()
        };
        assert_eq!(shown("42"), [42, 7]);
        assert_eq!(shown("#42"), [42]);
        assert_eq!(shown("#7"), [7]);
        assert_eq!(shown(" BO "), [42]);
        assert!(shown("nobody").is_empty());
    }
}
