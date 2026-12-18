//! Line-based three-way merge for customized managed guidance sections (HS2-762WT3).
//!
//! The base is the generated version the local edit started from, "yours" is the edited
//! section and "new" is the newly generated version. A side that left a region unchanged
//! takes the other side's change and identical changes merge. Anything else is a conflict:
//! nothing is applied, and the proposal carries Git-style markers for a person to resolve.

/// Opening marker of the local side of a conflict.
pub const CONFLICT_YOURS: &str = "<<<<<<< Your version";
/// Separator between the two sides of a conflict.
pub const CONFLICT_SEPARATOR: &str = "=======";
/// Closing marker of the new side of a conflict.
pub const CONFLICT_NEW: &str = ">>>>>>> New version";

/// The result of merging one section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge {
    /// The merged text, with conflict markers around each conflicting region.
    pub text: String,
    /// How many regions conflict; zero means the merge is clean.
    pub conflicts: usize,
}

impl Merge {
    pub fn is_clean(&self) -> bool {
        self.conflicts == 0
    }
}

/// Merge `yours` and `new` against their common `base`, line by line.
pub fn merge3(base: &str, yours: &str, new: &str) -> Merge {
    let base: Vec<&str> = base.lines().collect();
    let yours: Vec<&str> = yours.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let to_yours = matching(&base, &yours);
    let to_new = matching(&base, &new);
    let mut out: Vec<&str> = Vec::new();
    let mut conflicts = 0;
    let (mut i, mut j, mut k) = (0, 0, 0);
    loop {
        // A stable line is unchanged on both sides.
        while i < base.len() && to_yours[i] == Some(j) && to_new[i] == Some(k) {
            out.push(base[i]);
            i += 1;
            j += 1;
            k += 1;
        }
        if i == base.len() && j == yours.len() && k == new.len() {
            break;
        }
        // The next stable line closes this unstable region; matches are monotone, so its
        // positions are never behind the current ones.
        let (end_i, end_j, end_k) = (i..base.len())
            .find_map(|at| match (to_yours[at], to_new[at]) {
                (Some(y), Some(n)) => Some((at, y, n)),
                _ => None,
            })
            .unwrap_or((base.len(), yours.len(), new.len()));
        let (b, y, n) = (&base[i..end_i], &yours[j..end_j], &new[k..end_k]);
        if y == b {
            out.extend_from_slice(n);
        } else if n == b || y == n {
            out.extend_from_slice(y);
        } else {
            conflicts += 1;
            out.push(CONFLICT_YOURS);
            out.extend_from_slice(y);
            out.push(CONFLICT_SEPARATOR);
            out.extend_from_slice(n);
            out.push(CONFLICT_NEW);
        }
        (i, j, k) = (end_i, end_j, end_k);
    }
    Merge {
        text: out.join("\n"),
        conflicts,
    }
}

/// Whether `text` still holds a conflict marker line.
pub fn has_conflict_markers(text: &str) -> bool {
    text.lines().any(|line| {
        line.starts_with("<<<<<<< ") || line == CONFLICT_SEPARATOR || line.starts_with(">>>>>>> ")
    })
}

/// For each `a` line, the index of the `b` line it matches in one longest common
/// subsequence. Guidance sections are short, so the quadratic table is bounded.
fn matching(a: &[&str], b: &[&str]) -> Vec<Option<usize>> {
    let width = b.len() + 1;
    let mut table = vec![0u32; (a.len() + 1) * width];
    for x in (0..a.len()).rev() {
        for y in (0..b.len()).rev() {
            table[x * width + y] = if a[x] == b[y] {
                table[(x + 1) * width + y + 1] + 1
            } else {
                table[(x + 1) * width + y].max(table[x * width + y + 1])
            };
        }
    }
    let mut map = vec![None; a.len()];
    let (mut x, mut y) = (0, 0);
    while x < a.len() && y < b.len() {
        if a[x] == b[y] {
            map[x] = Some(y);
            x += 1;
            y += 1;
        } else if table[(x + 1) * width + y] >= table[x * width + y + 1] {
            x += 1;
        } else {
            y += 1;
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "# Title\none\ntwo\nthree\nfour";

    #[test]
    fn hs2_762wt3_unchanged_sides_take_the_other_change() {
        let new = "# Title\none\ntwo, revised\nthree\nfour\nfive";
        assert_eq!(merge3(BASE, BASE, new).text, new);
        let yours = "# Title\nmy one\ntwo\nthree\nfour";
        assert_eq!(merge3(BASE, yours, BASE).text, yours);
        assert_eq!(merge3(BASE, BASE, BASE).text, BASE);
    }

    #[test]
    fn hs2_762wt3_separate_edits_merge_cleanly() {
        let yours = "# Title\nmy one\ntwo\nthree\nfour";
        let new = "# Title\none\ntwo\nthree\nfour, revised\nfive";
        let merged = merge3(BASE, yours, new);
        assert!(merged.is_clean());
        assert_eq!(
            merged.text,
            "# Title\nmy one\ntwo\nthree\nfour, revised\nfive"
        );
    }

    #[test]
    fn hs2_762wt3_identical_changes_merge_once() {
        let both = "# Title\none\n2\nthree\nfour";
        assert_eq!(merge3(BASE, both, both).text, both);
    }

    #[test]
    fn hs2_762wt3_insertions_at_both_ends_and_deletions_merge() {
        let yours = "Preface\n# Title\none\ntwo\nthree\nfour";
        let new = "# Title\none\nthree\nfour\nAppendix";
        let merged = merge3(BASE, yours, new);
        assert!(merged.is_clean(), "{}", merged.text);
        assert_eq!(merged.text, "Preface\n# Title\none\nthree\nfour\nAppendix");
    }

    #[test]
    fn hs2_762wt3_overlapping_edits_conflict_with_markers() {
        let yours = "# Title\none\nmy two\nthree\nfour";
        let new = "# Title\none\nnew two\nthree\nfour";
        let merged = merge3(BASE, yours, new);
        assert_eq!(merged.conflicts, 1);
        assert_eq!(
            merged.text,
            "# Title\none\n<<<<<<< Your version\nmy two\n=======\nnew two\n>>>>>>> New version\nthree\nfour"
        );
        assert!(has_conflict_markers(&merged.text));
        assert!(!has_conflict_markers(BASE));
    }

    #[test]
    fn hs2_762wt3_edit_against_deletion_conflicts() {
        let yours = "# Title\none\nmy two\nthree\nfour";
        let new = "# Title\none\nthree\nfour";
        let merged = merge3(BASE, yours, new);
        assert_eq!(merged.conflicts, 1);
        assert!(
            merged
                .text
                .contains("<<<<<<< Your version\nmy two\n=======\n>>>>>>> New version")
        );
    }

    #[test]
    fn hs2_762wt3_empty_inputs_merge() {
        assert_eq!(merge3("", "", "").text, "");
        assert_eq!(merge3("", "", "added").text, "added");
        assert_eq!(merge3("", "mine", "").text, "mine");
        assert_eq!(merge3("", "mine", "theirs").conflicts, 1);
    }

    #[test]
    fn hs2_762wt3_merging_the_result_again_is_stable() {
        let yours = "# Title\nmy one\ntwo\nthree\nfour";
        let new = "# Title\none\ntwo\nthree\nfour, revised";
        let merged = merge3(BASE, yours, new).text;
        // The next refresh starts from the new version: the edit wins over an unchanged base.
        assert_eq!(merge3(new, &merged, new).text, merged);
    }
}
