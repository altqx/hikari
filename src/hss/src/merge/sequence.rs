const MAX_COMPARED_CELLS: usize = 4_000_000;

/// Merges two edits of a list of text pieces, or gives `None` where both changed the same place.
pub fn merge_sequence<'a>(
    base: &[&'a str],
    ours: &[&'a str],
    theirs: &[&'a str],
) -> Option<Vec<&'a str>> {
    if base.len() == ours.len() && base.len() == theirs.len() {
        return (0..base.len())
            .map(|i| pick(base[i], ours[i], theirs[i]))
            .collect();
    }
    let in_ours = matches(base, ours)?;
    let in_theirs = matches(base, theirs)?;
    let mut merged = Vec::new();
    let (mut b, mut o, mut t) = (0, 0, 0);
    loop {
        let anchor = (b..base.len()).find(|&i| in_ours[i].is_some() && in_theirs[i].is_some());
        let (b_end, o_end, t_end) = match anchor {
            Some(i) => (i, in_ours[i]?, in_theirs[i]?),
            None => (base.len(), ours.len(), theirs.len()),
        };
        let (was, mine, other) = (&base[b..b_end], &ours[o..o_end], &theirs[t..t_end]);
        merged.extend_from_slice(pick(was, mine, other)?);
        let Some(i) = anchor else {
            return Some(merged);
        };
        merged.push(base[i]);
        (b, o, t) = (i + 1, o_end + 1, t_end + 1);
    }
}

fn pick<T: PartialEq>(base: T, ours: T, theirs: T) -> Option<T> {
    if ours == theirs || theirs == base {
        Some(ours)
    } else if ours == base {
        Some(theirs)
    } else {
        None
    }
}

fn matches(base: &[&str], side: &[&str]) -> Option<Vec<Option<usize>>> {
    let prefix = base.iter().zip(side).take_while(|(a, b)| a == b).count();
    let suffix = base[prefix..]
        .iter()
        .rev()
        .zip(side[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut found = vec![None; base.len()];
    for (i, slot) in found.iter_mut().enumerate().take(prefix) {
        *slot = Some(i);
    }
    for back in 1..=suffix {
        found[base.len() - back] = Some(side.len() - back);
    }

    let old = &base[prefix..base.len() - suffix];
    let new = &side[prefix..side.len() - suffix];
    let width = new.len() + 1;
    if (old.len() + 1).checked_mul(width)? > MAX_COMPARED_CELLS {
        return None;
    }
    let mut common = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i * width + j] = if old[i] == new[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            found[prefix + i] = Some(prefix + j);
            i += 1;
            j += 1;
        } else if common[(i + 1) * width + j] >= common[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    Some(found)
}
