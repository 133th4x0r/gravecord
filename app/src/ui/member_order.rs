//! HideUserPresence moves selected members to the native Offline section for display only.
//! Preserve gateway indices for SYNC/INSERT/INVALIDATE and compress long unloaded stretches.
use super::{
    Density, Root,
    member_window::{self, RowHeights},
};
use dc_state::{
    Id,
    member_list::{MemberList, Row},
};
use std::collections::{BTreeMap, HashSet};

// Most points borrow a member. Only section headers need an owned row.
enum RowRef<'a> {
    Source(&'a Row),
    Header(Box<Row>),
}

// Each point describes a loaded row or the start of a whole gap. The display index
// advances for inserted rows while their source slot stays at the next gateway row.
struct Point<'a> {
    shown: usize,
    slot: usize,
    row: RowRef<'a>,
    height: f32,
}

pub(super) struct Layout<'a> {
    points: Vec<Point<'a>>,
    source_len: usize,
    pub heights: RowHeights,
}

impl Layout<'_> {
    fn point(&self, shown: usize) -> &Point<'_> {
        let end = self.points.partition_point(|p| p.shown <= shown);
        &self.points[end - 1]
    }

    pub fn row(&self, shown: usize) -> &Row {
        match &self.point(shown).row {
            RowRef::Source(row) => row,
            RowRef::Header(row) => row,
        }
    }

    fn slot(&self, shown: usize) -> usize {
        if shown >= self.heights.len() {
            return self.source_len;
        }
        let point = self.point(shown);
        point.slot + (shown - point.shown)
    }

    pub fn source_offset(&self, pixels: f32) -> f32 {
        let size = member_window::OFFICIAL_ROW;
        let row = member_window::official_offset(&self.heights, pixels) / size;
        let i = row as usize;
        let start = self.slot(i);
        let next = self.slot(i + 1);
        (start as f32 + (next - start) as f32 * row.fract()) * size
    }
}

impl Root {
    pub(super) fn private_member_layout<'a>(
        &self,
        list: &'a MemberList,
        kept: Option<&[usize]>,
    ) -> Option<Layout<'a>> {
        layout(
            list,
            kept,
            !super::plugin_hooks::no_role_headers::is_enabled(),
            self.ui_density(),
            |id| !self.shows_presence(id),
            |user| self.has_presence_line(user, self.guild),
        )
    }
}

// Source sections can arrive before their rows. Merge the two ordered iterators,
// preferring the group metadata when a SYNC also includes the header.
enum Source<'a> {
    Group(&'a str, u64),
    Member(&'a Row, &'a dc_state::User),
}

fn source_rows(list: &MemberList) -> impl Iterator<Item = (usize, Source<'_>)> {
    let mut groups = list
        .header_rows()
        .zip(&list.groups)
        .take_while(|(index, _)| *index < list.rows.len())
        .peekable();
    let mut rows = list.rows.populated().peekable();
    std::iter::from_fn(move || {
        if let Some(&(index, (id, count))) = groups.peek()
            && rows.peek().is_none_or(|&(&at, _)| at >= index)
        {
            groups.next();
            rows.next_if(|&(&at, _)| at == index);
            return Some((index, Source::Group(id, *count)));
        }
        let (&index, row) = rows.next()?;
        let entry = match row {
            Row::Group { id, count } => Source::Group(id, *count),
            Row::Member { user, .. } => Source::Member(row, user),
            Row::Unknown => unreachable!("populated rows never contain gaps"),
        };
        Some((index, entry))
    })
}

pub(super) fn hidden_online_count(list: &MemberList, hidden: impl Fn(Id) -> bool) -> u64 {
    let mut online = false;
    let mut count = 0;
    for (_, entry) in source_rows(list) {
        match entry {
            Source::Group(id, _) => online = id != "offline",
            Source::Member(_, user) if online && hidden(user.id) => count += 1,
            _ => {}
        }
    }
    count
}

fn sort_name(row: &Row) -> String {
    match row {
        Row::Member { nick, user, .. } => nick
            .as_deref()
            .unwrap_or_else(|| user.display_name())
            .to_lowercase(),
        _ => String::new(),
    }
}

fn layout<'a>(
    list: &'a MemberList,
    kept: Option<&[usize]>,
    headers: bool,
    density: Density,
    hidden: impl Fn(Id) -> bool,
    has_line: impl Fn(&dc_state::User) -> bool,
) -> Option<Layout<'a>> {
    let keep = |index| kept.is_none_or(|rows| rows.binary_search(&index).is_ok());
    let mut section = None;
    let mut offline = None;
    let mut already_offline = HashSet::new();
    let mut reduction = BTreeMap::<usize, u64>::new();
    let mut moving = Vec::new();
    for (index, entry) in source_rows(list) {
        match entry {
            Source::Group(id, _) => {
                section = Some(index);
                if id == "offline" {
                    offline = Some(index);
                }
            }
            Source::Member(row, user) if hidden(user.id) && keep(index) => {
                if section.is_some() && section == offline {
                    already_offline.insert(user.id);
                    continue;
                }
                if let Some(header) = section {
                    *reduction.entry(header).or_default() += 1;
                }
                moving.push((sort_name(row), user.id, row));
            }
            _ => {}
        }
    }
    if moving.is_empty() {
        return None;
    }
    // Overlapping pages may briefly include both the old and the new row for a user.
    moving.retain(|&(_, id, _)| already_offline.insert(id));
    moving.sort_unstable_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    let added = moving.len() as u64;
    let mut pending = moving.into_iter().peekable();
    let normal = density.member_row_height(false);
    let mut points = Vec::with_capacity(list.rows.populated_len() + list.groups.len());
    let mut shown = 0;
    let end = list.rows.len();
    let mut cursor = 0;
    let mut in_offline = false;
    // Insertions share the next source slot. A page can contain gaps; never sort unseen users
    // or treat the page's display index as the index Discord should send next.
    for (index, entry) in source_rows(list)
        .map(|(i, row)| (i, Some(row)))
        .chain([(end, None)])
    {
        if in_offline && pending.peek().is_some() {
            let before = match entry {
                Some(Source::Member(row, _)) if cursor == index => Some(sort_name(row)),
                _ => None,
            };
            while pending
                .peek()
                .is_some_and(|(name, _, _)| before.as_ref().is_none_or(|other| name <= other))
            {
                let (_, _, row) = pending.next().unwrap();
                points.push(Point {
                    shown,
                    slot: cursor,
                    row: RowRef::Source(row),
                    height: normal,
                });
                shown += 1;
            }
        }
        if cursor < index {
            points.push(Point {
                shown,
                slot: cursor,
                row: RowRef::Source(&Row::Unknown),
                height: normal,
            });
            shown += index - cursor;
        }
        let Some(entry) = entry else { break };
        cursor = index + 1;
        match entry {
            Source::Group(id, count) => {
                in_offline = id == "offline";
                let minus = reduction.get(&index).copied().unwrap_or_default();
                let plus = if Some(index) == offline { added } else { 0 };
                let count = count.saturating_sub(minus).saturating_add(plus);
                if headers && (keep(index) || plus > 0) && (count > 0 || minus == 0) {
                    points.push(Point {
                        shown,
                        slot: index,
                        row: RowRef::Header(Box::new(Row::Group {
                            id: id.to_owned(),
                            count,
                        })),
                        height: density.member_group_height(),
                    });
                    shown += 1;
                }
            }
            Source::Member(row, user) if keep(index) => {
                let masked = hidden(user.id);
                if masked && !in_offline {
                    continue;
                }
                let line = !masked && has_line(user);
                points.push(Point {
                    shown,
                    slot: index,
                    row: RowRef::Source(row),
                    height: density.member_row_height(line),
                });
                shown += 1;
            }
            _ => {}
        }
    }
    if offline.is_none() && added > 0 && headers {
        points.push(Point {
            shown,
            slot: end,
            row: RowRef::Header(Box::new(Row::Group {
                id: "offline".to_owned(),
                count: added,
            })),
            height: density.member_group_height(),
        });
        shown += 1;
    }
    for (_, _, row) in pending {
        points.push(Point {
            shown,
            slot: end,
            row: RowRef::Source(row),
            height: normal,
        });
        shown += 1;
    }
    let heights = RowHeights::new(shown, normal, points.iter().map(|p| (p.shown, p.height)));
    Some(Layout {
        points,
        source_len: end,
        heights,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn people() -> MemberList {
        let mut list = MemberList::default();
        list.apply(&json!({
            "groups": [{"id": "7","count":1},{"id":"online","count":1},{"id":"offline","count":2}],
            "ops":[{"op":"SYNC","range":[0,6],"items":[
                {"group":{"id":"7"}},
                {"member":{"user":{"id":"1","username":"Zoe"},"roles":["7"],"presence":{"status":"online"}}},
                {"group":{"id":"online"}},
                {"member":{"user":{"id":"2","username":"Luna"},"roles":[],"presence":{"status":"dnd"}}},
                {"group":{"id":"offline"}},
                {"member":{"user":{"id":"3","username":"Ari"},"roles":["4","7"]}},
                {"member":{"user":{"id":"4","username":"Zen"},"nick":"Ana","roles":["9"]}}
            ]}]
        }));
        list
    }

    fn names(view: &Layout<'_>) -> Vec<String> {
        (0..view.heights.len())
            .map(|index| match view.row(index) {
                Row::Group { id, count } => format!("{id}:{count}"),
                Row::Member { user, .. } => user.username.clone(),
                Row::Unknown => "?".to_owned(),
            })
            .collect()
    }

    #[test]
    fn moves_only_selected_role_members_preserving_other_rows_and_gateway_groups() {
        let list = people();
        let view = layout(
            &list,
            None,
            true,
            Density::Default,
            |u| u == 1,
            |u| u.id == 2,
        )
        .unwrap();
        assert_eq!(
            names(&view),
            ["online:1", "Luna", "offline:3", "Ari", "Zen", "Zoe"]
        );
        assert_eq!(
            view.heights.iter().collect::<Vec<_>>(),
            [42., 44., 42., 42., 42., 42.]
        );
        assert_eq!(list.group_at(0), Some(("7", 1)));
        assert_eq!(list.group_at(4), Some(("offline", 2)));
        assert_eq!(hidden_online_count(&list, |u| u == 1 || u == 3), 1);
        let view = layout(&list, None, true, Density::Default, |u| u == 2, |_| false).unwrap();
        assert_eq!(
            names(&view),
            ["7:1", "Zoe", "offline:3", "Ari", "Zen", "Luna"]
        );
        assert!(layout(&list, None, true, Density::Default, |u| u == 3, |_| false).is_none());
        assert!(layout(&list, None, true, Density::Default, |_| false, |_| false).is_none());
    }

    #[test]
    fn an_empty_selection_and_unloaded_users_leave_the_original_view_alone() {
        let list = people();
        for selected in [None, Some(999)] {
            let hidden = |id| Some(id) == selected;
            assert_eq!(hidden_online_count(&list, hidden), 0);
            assert!(layout(&list, None, true, Density::Default, hidden, |_| true).is_none());
        }
        let view = layout(&list, None, true, Density::Default, |_| true, |_| false).unwrap();
        assert_eq!(names(&view), ["offline:4", "Ari", "Zen", "Luna", "Zoe"]);
        assert_eq!(list.group_at(0), Some(("7", 1)));
    }

    #[test]
    fn missing_offline_section_is_created_and_existing_headers_keep_their_counts() {
        let mut list = MemberList::default();
        list.apply(&json!({"groups":[{"id":"online","count":3}],
            "ops":[{"op":"SYNC","range":[1,3],"items":[
            {"member":{"user":{"id":"1","username":"Zoe"},"roles":[]}},
            {"member":{"user":{"id":"2","username":"Luna"},"roles":[]}},
            {"member":{"user":{"id":"3","username":"Ari"},"roles":[]}}
        ]}]}));
        let view = layout(&list, None, true, Density::Default, |u| u != 2, |_| false).unwrap();
        assert_eq!(
            names(&view),
            ["online:1", "Luna", "offline:2", "Ari", "Zoe"]
        );
        let view = layout(
            &list,
            Some(&[0, 1, 2]),
            false,
            Density::Compact,
            |u| u != 2,
            |_| false,
        )
        .unwrap();
        assert_eq!(names(&view), ["Luna", "Zoe"]);
        assert!(
            layout(
                &list,
                Some(&[0, 2]),
                false,
                Density::Compact,
                |u| u != 2,
                |_| false
            )
            .is_none()
        );
    }

    #[test]
    fn unsent_headers_and_overlapping_pages_show_a_hidden_user_only_once() {
        let mut list = people();
        list.apply(&json!({"ops":[
            {"op":"INVALIDATE","range":[2,2]},
            {"op":"UPDATE","index":5,"item":{"member":{"user":{"id":"2","username":"Luna"},"roles":[]}}}
        ]}));
        let hidden = |id| id == 2;
        let view = layout(&list, None, true, Density::Default, hidden, |_| true).unwrap();
        assert_eq!(names(&view), ["7:1", "Zoe", "offline:2", "Luna", "Zen"]);
        assert_eq!(view.heights.get(3), 42.);
        assert_eq!(hidden_online_count(&list, hidden), 1);

        list.apply(&json!({"ops":[{"op":"INVALIDATE","range":[3,3]}]}));
        assert_eq!(hidden_online_count(&list, hidden), 0);
        assert!(layout(&list, None, true, Density::Default, hidden, |_| true).is_none());
    }

    #[test]
    fn headers_take_precedence_over_stale_rows_at_the_same_index() {
        let mut list = people();
        list.apply(&json!({"ops":[
            {"op":"UPDATE","index":4,"item":{"member":{"user":{"id":"8","username":"Old"},"roles":[]}}}
        ]}));
        let hidden = |id| id == 8 || id == 2;
        assert_eq!(hidden_online_count(&list, hidden), 1);
        let view = layout(&list, None, true, Density::Default, hidden, |_| false).unwrap();
        assert_eq!(
            names(&view),
            ["7:1", "Zoe", "offline:3", "Ari", "Zen", "Luna"]
        );
    }

    #[test]
    fn sparse_pages_keep_monotone_source_offsets_without_allocating_a_million_rows() {
        let mut list = MemberList::default();
        list.apply(
            &json!({"groups":[{"id":"online","count":400000},{"id":"offline","count":400000}],
            "ops":[{"op":"SYNC","range":[1,1],"items":[
             {"member":{"user":{"id":"17","username":"Ana"},"roles":[]}}
            ]}]}),
        );
        let view = layout(&list, None, true, Density::Default, |u| u == 17, |_| false).unwrap();
        assert_eq!(view.heights.len(), 800002);
        assert!(view.points.len() < 8);
        assert_eq!(view.source_offset(300. * 42.), 301. * 42.);
        assert!(matches!(view.row(400000), Row::Group {id,count:400001} if id == "offline"));
        assert!(matches!(view.row(400001), Row::Member { user, .. } if user.id == 17));
        assert_eq!(view.slot(799999), 799999);
        assert!(
            view.points
                .windows(2)
                .all(|pair| pair[0].slot <= pair[1].slot)
        );
    }
}
