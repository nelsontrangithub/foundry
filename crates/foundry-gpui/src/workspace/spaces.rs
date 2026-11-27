//! A space is a named set of projects and Bots: the work a window is for.
//!
//! Membership is a view, not ownership. A folder may belong to several
//! spaces and its sessions appear in each; removing it from one only
//! hides it there. The same holds for Bots, which keep running wherever
//! they are listed.
use super::Workspace;
use foundry_core::files::path_key;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SpaceDef {
    pub id: String,
    pub name: String,
    pub projects: Vec<String>,
    pub bots: Vec<String>,
    /// The space's color; unset, it is the hue its id hashes to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(
        default,
        deserialize_with = "read_icon_letters",
        skip_serializing_if = "Option::is_none"
    )]
    icon_letters: Option<String>,
    /// The chat background every session in this space shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<foundry_core::project_appearance::Background>,
}

impl SpaceDef {
    pub(crate) fn apply_window_edits(&mut self, before: &Self, edited: &Self) {
        if edited.name != before.name {
            self.name.clone_from(&edited.name);
        }
        if edited.color != before.color {
            self.color = edited.color;
        }
        if edited.icon_letters != before.icon_letters {
            self.icon_letters.clone_from(&edited.icon_letters);
        }
        if edited.background != before.background {
            self.background.clone_from(&edited.background);
        }
        if edited.projects != before.projects {
            let before: HashSet<_> = before.projects.iter().map(|path| path_key(path)).collect();
            let edited_keys: HashSet<_> =
                edited.projects.iter().map(|path| path_key(path)).collect();
            self.projects.retain(|path| {
                let key = path_key(path);
                !before.contains(&key) || edited_keys.contains(&key)
            });
            let mut current: HashSet<_> = self.projects.iter().map(|path| path_key(path)).collect();
            self.projects.extend(
                edited
                    .projects
                    .iter()
                    .filter(|path| {
                        let key = path_key(path);
                        !before.contains(&key) && current.insert(key)
                    })
                    .cloned(),
            );
        }
    }

    pub(crate) fn icon_letters(&self) -> &str {
        self.icon_letters.as_deref().unwrap_or_default()
    }

    pub(crate) fn set_icon_letters(&mut self, text: &str) -> bool {
        let next = normalize_icon_letters(text);
        if self.icon_letters == next {
            return false;
        }
        self.icon_letters = next;
        true
    }

    pub(crate) fn icon_text(&self) -> String {
        self.icon_letters.clone().unwrap_or_else(|| {
            self.name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map_or_else(|| "V".into(), |c| c.to_uppercase().to_string())
        })
    }
}

fn normalize_icon_letters(text: &str) -> Option<String> {
    let letters: String = text
        .graphemes(true)
        // Preserve accents, but bound the bytes a combining sequence can store.
        .filter(|g| g.len() <= 32 && g.chars().next().is_some_and(char::is_alphabetic))
        .take(2)
        .collect();
    (!letters.is_empty()).then_some(letters)
}

fn read_icon_letters<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?
        .as_deref()
        .and_then(normalize_icon_letters))
}

#[test]
fn workspace_icon_letters_survive_rename_and_restore() {
    let mut def: SpaceDef = serde_json::from_value(serde_json::json!({
        "id": "test-space",
        "name": "Main"
    }))
    .unwrap();
    assert_eq!(def.icon_text(), "M");
    assert!(def.set_icon_letters("1a\u{301}WZ"));
    let saved = serde_json::to_string(&def).unwrap();
    let mut restored: SpaceDef = serde_json::from_str(&saved).unwrap();
    restored.name = "Side projects".into();
    assert_eq!(restored.icon_text(), "a\u{301}W");
    assert!(restored.set_icon_letters(""));
    assert_eq!(restored.icon_text(), "S");
    assert!(
        serde_json::to_value(&restored)
            .unwrap()
            .get("icon_letters")
            .is_none()
    );
}

pub(crate) const FIRST_SPACE_NAME: &str = "Main";

static NEXT_SPACE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn new_id() -> String {
    let seq = NEXT_SPACE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("vk-{nanos:x}-{seq:x}")
}

impl Workspace {
    pub(crate) fn is_project_available(&self, path: &str) -> bool {
        let key = path_key(path);
        !path.is_empty()
            && !self.deleted_projects.contains(&key)
            && self.project_archive.get(&key) != Some(&true)
    }

    /// The first launch after spaces exist keeps everything visible by
    /// putting every known project into one space. Bots join through
    /// the shared roster once it loads.
    pub(crate) fn ensure_spaces(&mut self) {
        if self.spaces.is_empty() {
            let projects = self
                .projects
                .iter()
                .filter(|p| self.is_project_available(p))
                .cloned()
                .collect();
            Arc::make_mut(&mut self.spaces).push(SpaceDef {
                id: new_id(),
                name: FIRST_SPACE_NAME.into(),
                projects,
                bots: Vec::new(),
                ..Default::default()
            });
        }
        if !self.spaces.iter().any(|v| v.id == self.active_space) {
            self.active_space = self.spaces[0].id.clone();
        }
    }

    pub(crate) fn active_space(&self) -> Option<&SpaceDef> {
        self.spaces.iter().find(|v| v.id == self.active_space)
    }

    /// Bots this window should not list: seen, and not in the active space.
    pub(crate) fn hidden_bots(&self) -> std::collections::HashSet<String> {
        let active = self.active_space();
        self.seen_bots
            .iter()
            .filter(|b| active.is_some_and(|v| !v.bots.contains(b)))
            .cloned()
            .collect()
    }

    pub(crate) fn space_mut(&mut self, id: &str) -> Option<&mut SpaceDef> {
        let index = self.spaces.iter().position(|v| v.id == id)?;
        Arc::make_mut(&mut self.spaces).get_mut(index)
    }

    /// The active space's projects that still exist, in its own order.
    pub(crate) fn space_projects(&self) -> Vec<String> {
        let Some(active) = self.active_space() else {
            return self
                .projects
                .iter()
                .filter(|p| self.is_project_available(p))
                .cloned()
                .collect();
        };
        active
            .projects
            .iter()
            .filter(|p| self.is_project_available(p))
            .cloned()
            .collect()
    }

    pub(crate) fn space_has_project(&self, path: &str) -> bool {
        self.space_for_project(path) == Some(self.active_space.as_str())
    }

    pub(crate) fn space_has_bot(&self, id: &str) -> bool {
        self.active_space()
            .is_some_and(|v| v.bots.iter().any(|b| b == id))
    }

    pub(crate) fn bot_hidden_in_space(&self, id: &str) -> bool {
        // The roster can become available before first placement runs.
        self.seen_bots.contains(id) && !self.space_has_bot(id)
    }

    pub(crate) fn space_for_project(&self, path: &str) -> Option<&str> {
        if !self.is_project_available(path) {
            return None;
        }
        let key = path_key(path);
        self.active_space()
            .into_iter()
            .chain(self.spaces.iter())
            .find(|v| v.projects.iter().any(|p| path_key(p) == key))
            .map(|v| v.id.as_str())
    }

    /// Restore the window within its saved space, even if an old snapshot
    /// paired that space with an unrelated project or session.
    pub(crate) fn reconcile_project_scope(&mut self) -> bool {
        self.reconcile_project_scope_where(|_| true)
    }

    pub(crate) fn reconcile_project_scope_where(&mut self, allowed: impl Fn(&str) -> bool) -> bool {
        if self.space_has_project(&self.project) && allowed(&self.project) {
            return false;
        }
        let landing = self.space_landing_where(&self.active_space, allowed);
        if self.project == landing {
            return false;
        }
        self.project = landing;
        self.active = None;
        true
    }

    /// Adds a folder to exactly the space `id`; also lists it as a
    /// project. Unlike `add_project`, a new folder does not also join the
    /// active space.
    pub(crate) fn add_project_to_space(&mut self, id: &str, path: &str) {
        if path.is_empty() {
            return;
        }
        self.deleted_projects.remove(&path_key(path));
        self.register_project(path);
        self.join_space(id, path);
    }

    /// Lists `path` in space `id` if it is not already there.
    pub(super) fn join_space(&mut self, id: &str, path: &str) {
        let key = path_key(path);
        if let Some(index) = self.spaces.iter().position(|v| v.id == id)
            && !self.spaces[index]
                .projects
                .iter()
                .any(|p| path_key(p) == key)
        {
            Arc::make_mut(&mut self.spaces)[index]
                .projects
                .push(path.to_owned());
        }
    }

    pub(crate) fn remove_project_from_space(&mut self, id: &str, path: &str) {
        let key = path_key(path);
        if let Some(v) = self.space_mut(id) {
            v.projects.retain(|p| path_key(p) != key);
        }
        if self
            .space_project
            .get(id)
            .is_some_and(|p| path_key(p) == key)
        {
            self.space_project.remove(id);
        }
    }

    pub(crate) fn purge_project_from_spaces(&mut self, path: &str) {
        let key = path_key(path);
        for v in Arc::make_mut(&mut self.spaces) {
            v.projects.retain(|p| path_key(p) != key);
        }
        self.space_project.retain(|_, p| path_key(p) != key);
    }

    /// A Bot belongs to one space: adding it here takes it out of any other.
    #[cfg(test)]
    pub(crate) fn move_bot_to_space(&mut self, id: &str, bot: &str) {
        move_bot(Arc::make_mut(&mut self.spaces).as_mut_slice(), id, bot);
        Arc::make_mut(&mut self.seen_bots).insert(bot.to_owned());
    }

    pub(crate) fn create_space(&mut self, name: &str) -> String {
        let id = new_id();
        Arc::make_mut(&mut self.spaces).push(SpaceDef {
            id: id.clone(),
            name: name.to_owned(),
            ..Default::default()
        });
        id
    }

    /// The last space cannot be deleted; a window always has one.
    pub(crate) fn delete_space(&mut self, id: &str) -> bool {
        if self.spaces.len() <= 1 {
            return false;
        }
        Arc::make_mut(&mut self.spaces).retain(|v| v.id != id);
        self.space_project.remove(id);
        if self.active_space == id {
            self.active_space = self.spaces[0].id.clone();
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn assign_unowned_bots(&mut self, roster: &[String]) -> bool {
        reconcile_bots(
            Arc::make_mut(&mut self.spaces).as_mut_slice(),
            Arc::make_mut(&mut self.seen_bots),
            &self.active_space,
            roster,
        )
    }

    /// The project to show on entering a space: the one it last showed,
    /// else its first.
    pub(crate) fn space_landing(&self, id: &str) -> String {
        self.space_landing_where(id, |_| true)
    }

    pub(crate) fn space_landing_where(&self, id: &str, allowed: impl Fn(&str) -> bool) -> String {
        let Some(v) = self.spaces.iter().find(|v| v.id == id) else {
            return String::new();
        };
        self.space_project
            .get(id)
            .filter(|p| {
                self.is_project_available(p)
                    && allowed(p)
                    && v.projects.iter().any(|q| path_key(q) == path_key(p))
            })
            .cloned()
            .or_else(|| {
                v.projects
                    .iter()
                    .find(|p| self.is_project_available(p) && allowed(p))
                    .cloned()
            })
            .unwrap_or_default()
    }
}

pub(crate) fn move_bot(spaces: &mut [SpaceDef], destination: &str, bot: &str) {
    for def in spaces {
        if def.id == destination {
            if !def.bots.iter().any(|id| id == bot) {
                def.bots.push(bot.to_owned());
            }
        } else {
            def.bots.retain(|id| id != bot);
        }
    }
}

/// Place newly committed Bots and remove deleted ones from every space.
/// A deliberately unassigned Bot stays out until someone adds it again.
pub(crate) fn reconcile_bots(
    spaces: &mut [SpaceDef],
    seen: &mut HashSet<String>,
    destination: &str,
    roster: &[String],
) -> bool {
    let current: HashSet<_> = roster.iter().collect();
    let mut changed = false;
    for def in spaces.iter_mut() {
        let before = def.bots.len();
        def.bots.retain(|id| current.contains(id));
        changed |= def.bots.len() != before;
    }
    let before = seen.len();
    seen.retain(|id| current.contains(id));
    changed |= seen.len() != before;
    let unowned: Vec<_> = roster
        .iter()
        .filter(|id| !seen.contains(*id) && !spaces.iter().any(|def| def.bots.contains(id)))
        .cloned()
        .collect();
    for id in roster {
        changed |= seen.insert(id.clone());
    }
    let landing = spaces
        .iter()
        .position(|def| def.id == destination)
        .unwrap_or(0);
    if !unowned.is_empty()
        && let Some(def) = spaces.get_mut(landing)
    {
        def.bots.extend(unowned);
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(projects: &[&str]) -> Workspace {
        let mut w = Workspace::default();
        for p in projects {
            w.add_project(p);
        }
        w.ensure_spaces();
        w
    }

    #[test]
    fn existing_projects_migrate_into_one_space() {
        let w = workspace(&["/a", "/b"]);
        assert_eq!(w.spaces.len(), 1);
        assert_eq!(w.active_space().unwrap().name, FIRST_SPACE_NAME);
        assert_eq!(w.space_projects(), ["/a", "/b"]);
    }

    #[test]
    fn a_project_can_belong_to_several_spaces() {
        let mut w = workspace(&["/a", "/b"]);
        let first = w.active_space.clone();
        let second = w.create_space("Side");
        w.add_project_to_space(&second, "/a");
        w.active_space = second.clone();
        assert_eq!(w.space_projects(), ["/a"]);
        assert!(!w.space_has_project("/b"));
        // Removing it here keeps it in the first space and in the app.
        w.remove_project_from_space(&second, "/a");
        assert!(w.space_projects().is_empty());
        w.active_space = first;
        assert_eq!(w.space_projects(), ["/a", "/b"]);
        assert!(w.projects.contains(&"/a".to_owned()));
    }

    #[test]
    fn a_new_folder_added_to_another_space_stays_out_of_the_active_one() {
        let mut w = workspace(&["/a"]);
        let main = w.active_space.clone();
        let side = w.create_space("Side");
        w.add_project_to_space(&side, "/new");
        assert!(w.projects.contains(&"/new".to_owned()));
        assert_eq!(w.space_projects(), ["/a"], "Main does not gain it");
        w.active_space = side;
        assert_eq!(w.space_projects(), ["/new"]);
        // A folder the app has never seen, arriving without a target, still
        // joins the space in view.
        w.active_space = main;
        w.add_project("/other");
        assert_eq!(w.space_projects(), ["/a", "/other"]);
    }

    #[test]
    fn bots_join_the_active_space_and_leave_when_deleted() {
        let mut w = workspace(&["/a"]);
        let first = w.active_space.clone();
        assert!(w.assign_unowned_bots(&["old".into()]));
        let second = w.create_space("Side");
        w.active_space = second.clone();
        assert!(w.assign_unowned_bots(&["old".into(), "new".into()]));
        assert!(w.space_has_bot("new"));
        assert!(!w.space_has_bot("old"));
        w.active_space = first.clone();
        assert!(w.space_has_bot("old"));
        assert!(w.assign_unowned_bots(&["new".into()]));
        assert!(!w.space_has_bot("old"));
        assert!(!w.assign_unowned_bots(&["new".into()]));
        // Removed from every space on purpose: it does not come back.
        Arc::make_mut(&mut w.spaces)
            .iter_mut()
            .for_each(|v| v.bots.clear());
        assert!(!w.assign_unowned_bots(&["new".into()]));
        assert!(!w.spaces.iter().any(|v| v.bots.contains(&"new".to_owned())));
    }

    #[test]
    fn a_bot_moves_rather_than_spreads_across_spaces() {
        let mut w = workspace(&["/a"]);
        let first = w.active_space.clone();
        w.assign_unowned_bots(&["bot".into()]);
        let second = w.create_space("Side");
        w.move_bot_to_space(&second, "bot");
        let holders: Vec<_> = w
            .spaces
            .iter()
            .filter(|v| v.bots.contains(&"bot".to_owned()))
            .map(|v| v.id.clone())
            .collect();
        assert_eq!(holders, [second]);
        assert!(!w.space_has_bot("bot"), "{first} no longer lists it");
    }

    #[test]
    fn the_last_space_stays_and_landing_follows_memory() {
        let mut w = workspace(&["/a", "/b"]);
        let only = w.active_space.clone();
        assert!(!w.delete_space(&only));
        assert_eq!(w.space_landing(&only), "/a");
        w.space_project.insert(only.clone(), "/b".into());
        assert_eq!(w.space_landing(&only), "/b");
        let other = w.create_space("Other");
        w.active_space = other.clone();
        assert!(w.delete_space(&other));
        assert_eq!(w.active_space, only);
    }

    #[test]
    fn saved_state_round_trips_spaces() {
        let mut w = workspace(&["/a"]);
        let id = w.create_space("Side");
        w.add_project_to_space(&id, "/a");
        let restored: Workspace =
            serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
        assert_eq!(restored.spaces, w.spaces);
        assert_eq!(restored.active_space, w.active_space);
    }
}
