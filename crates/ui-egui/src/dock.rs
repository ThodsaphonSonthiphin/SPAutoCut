//! Premiere-style docking: a tree of splits and tab groups. Panels are rounded frames separated by
//! thin gutters; each group has a tab strip (active tab bright, with a panel menu "≡"); the focused
//! panel gets a blue outline. Gutters drag to resize; workspaces are serialized trees.

use egui::{Align2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use serde::{Deserialize, Serialize};

use craft_ui::layout::{ResizeHandle, ResizeHandleStyle, SplitAxis, SplitSize as SharedSplitSize, split_rect};

use crate::icons::{self, Icon};
use crate::theme::Tokens;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PanelKind {
    Project,
    MediaBrowser,
    Libraries,
    Info,
    Effects,
    Markers,
    History,
    Source,
    EffectControls,
    AudioClipMixer,
    Metadata,
    Program,
    Timeline,
    Tools,
    AudioMeters,
    AudioTrackMixer,
    LumetriColor,
    LumetriScopes,
    EssentialGraphics,
    EssentialSound,
    TextToSpeech,
    GenerateAudio,
    Generate,
    Properties,
    Text,
    Script,
    Events,
    Progress,
    ReferenceMonitor,
    Timecode,
    ProjectNotes,
    Showcase,
    /// The video template browser: starters and saved templates, filled and built.
    Templates,
    /// Recipes: one-click chains of commands and AutoCut intents, run as a job; recording an edit as one.
    Recipes,
}

impl PanelKind {
    pub const ALL: [PanelKind; 34] = [
        PanelKind::Project,
        PanelKind::MediaBrowser,
        PanelKind::Libraries,
        PanelKind::Info,
        PanelKind::Effects,
        PanelKind::Markers,
        PanelKind::History,
        PanelKind::Source,
        PanelKind::EffectControls,
        PanelKind::AudioClipMixer,
        PanelKind::Metadata,
        PanelKind::Program,
        PanelKind::Timeline,
        PanelKind::Tools,
        PanelKind::AudioMeters,
        PanelKind::AudioTrackMixer,
        PanelKind::LumetriColor,
        PanelKind::LumetriScopes,
        PanelKind::EssentialGraphics,
        PanelKind::EssentialSound,
        PanelKind::TextToSpeech,
        PanelKind::GenerateAudio,
        PanelKind::Generate,
        PanelKind::Properties,
        PanelKind::Text,
        PanelKind::Script,
        PanelKind::Events,
        PanelKind::Progress,
        PanelKind::ReferenceMonitor,
        PanelKind::Timecode,
        PanelKind::ProjectNotes,
        PanelKind::Showcase,
        PanelKind::Templates,
        PanelKind::Recipes,
    ];
    /// The name shown on tabs and in menus (Script reads Lined Script).
    pub fn title(self) -> &'static str {
        display_name(self.context_name())
    }
    /// Panel name used in saved shortcut contexts and control responses.
    pub fn context_name(self) -> &'static str {
        match self {
            PanelKind::Project => "Project",
            PanelKind::MediaBrowser => "Media Browser",
            PanelKind::Libraries => "Libraries",
            PanelKind::Info => "Info",
            PanelKind::Effects => "Effects",
            PanelKind::Markers => "Markers",
            PanelKind::History => "History",
            PanelKind::Source => "Source",
            PanelKind::EffectControls => "Effect Controls",
            PanelKind::AudioClipMixer => "Audio Clip Mixer",
            PanelKind::Metadata => "Metadata",
            PanelKind::Program => "Program",
            PanelKind::Timeline => "Timeline",
            PanelKind::Tools => "Tools",
            PanelKind::AudioMeters => "Audio Meters",
            PanelKind::AudioTrackMixer => "Audio Track Mixer",
            PanelKind::LumetriColor => "Lumetri Color",
            PanelKind::LumetriScopes => "Lumetri Scopes",
            PanelKind::EssentialGraphics => "Essential Graphics",
            PanelKind::EssentialSound => "Essential Sound",
            PanelKind::TextToSpeech => "Text to Speech",
            PanelKind::GenerateAudio => "Generate Audio",
            PanelKind::Generate => "Generate",
            PanelKind::Properties => "Properties",
            PanelKind::Text => "Text",
            PanelKind::Script => "Script",
            PanelKind::Events => "Events",
            PanelKind::Progress => "Progress",
            PanelKind::ReferenceMonitor => "Reference Monitor",
            PanelKind::Timecode => "Timecode",
            PanelKind::ProjectNotes => "Project Notes",
            PanelKind::Showcase => "Showcase",
            PanelKind::Templates => "Templates",
            PanelKind::Recipes => "Recipes",
        }
    }
    pub fn id(self) -> String {
        format!("{self:?}")
    }
    pub fn from_name(s: &str) -> Option<PanelKind> {
        let n = s.to_ascii_lowercase().replace([' ', '_', '-'], "");
        Self::ALL.iter().copied().find(|p| format!("{p:?}").to_ascii_lowercase() == n || p.title().to_ascii_lowercase().replace(' ', "") == n)
    }
    /// Window-menu shortcut (Premiere: Shift+1..9).
    pub fn window_shortcut(self) -> Option<&'static str> {
        match self {
            PanelKind::Project => Some("Shift+1"),
            PanelKind::Source => Some("Shift+2"),
            PanelKind::Timeline => Some("Shift+3"),
            PanelKind::Program => Some("Shift+4"),
            PanelKind::EffectControls => Some("Shift+5"),
            PanelKind::AudioClipMixer => Some("Shift+9"),
            PanelKind::Effects => Some("Shift+7"),
            PanelKind::MediaBrowser => Some("Shift+8"),
            PanelKind::AudioTrackMixer => Some("Shift+6"),
            _ => None,
        }
    }
    /// Narrow chrome-less panels (no tab strip; a slim grip instead).
    pub fn compact(self) -> bool {
        matches!(self, PanelKind::Tools | PanelKind::AudioMeters)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SplitSize {
    Ratio(f32),
    /// First child has a fixed size in points.
    FixedA(f32),
    /// Second child has a fixed size in points.
    FixedB(f32),
}

impl SplitSize {
    fn shared(self) -> SharedSplitSize {
        match self {
            Self::Ratio(value) => SharedSplitSize::Ratio(value),
            Self::FixedA(value) => SharedSplitSize::FixedFirst(value),
            Self::FixedB(value) => SharedSplitSize::FixedSecond(value),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DockNode {
    /// `vertical`: children stacked top/bottom; else side by side.
    Split {
        vertical: bool,
        size: SplitSize,
        a: Box<DockNode>,
        b: Box<DockNode>,
    },
    Tabs {
        panels: Vec<PanelKind>,
        active: usize,
    },
}

fn tabs(p: &[PanelKind], active: usize) -> DockNode {
    DockNode::Tabs { panels: p.to_vec(), active }
}
fn hsplit(size: SplitSize, a: DockNode, b: DockNode) -> DockNode {
    DockNode::Split { vertical: false, size, a: Box::new(a), b: Box::new(b) }
}
fn vsplit(size: SplitSize, a: DockNode, b: DockNode) -> DockNode {
    DockNode::Split { vertical: true, size, a: Box::new(a), b: Box::new(b) }
}

/// Display label for a panel or shortcut context.
pub fn display_name(name: &str) -> &str {
    match name {
        "Script" => "Lined Script",
        other => other,
    }
}

/// The shared appearance of document tabs (Lined Script's script tabs).
pub(crate) struct DocumentTab {
    label: std::sync::Arc<egui::Galley>,
    selected: bool,
    show_close: bool,
}

impl DocumentTab {
    pub(crate) const STRIP_INSET: f32 = 12.0;
    pub(crate) const GAP: f32 = 8.0;

    pub(crate) fn new(painter: &egui::Painter, name: &str, selected: bool, closable: bool) -> Self {
        let label = painter.layout_no_wrap(name.to_owned(), Tokens::ui(12.0), egui::Color32::WHITE);
        Self { label, selected, show_close: selected && closable }
    }

    fn label_offset(&self) -> f32 {
        8.0 + if self.show_close { 16.0 } else { 0.0 }
    }

    pub(crate) fn width(&self) -> f32 {
        self.label_offset() + self.label.size().x + 8.0
    }

    /// Draw inside the caller's tab hit target. The caller handles document-specific actions.
    pub(crate) fn show(self, ui: &mut egui::Ui, painter: &egui::Painter, tab: &egui::Response, close_id: egui::Id, t: &Tokens) -> Option<egui::Response> {
        tab.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, tab.enabled(), self.selected, self.label.text()));
        ui.ctx().accesskit_node_builder(tab.id, |node| {
            node.set_role(egui::accesskit::Role::Tab);
            node.set_selected(self.selected);
        });
        paint_widget_focus(painter, tab, t);
        let rect = tab.rect;
        let label_x = rect.left() + self.label_offset();
        let label_right = (label_x + self.label.size().x).min(rect.right() - 8.0);
        let col = if self.selected || tab.hovered() { t.tab_text_active } else { t.tab_text };
        let text = painter.with_clip_rect(Rect::from_min_max(rect.min, pos2(rect.right() - 8.0, rect.bottom())));
        text.galley_with_override_text_color(pos2(label_x, rect.center().y - self.label.size().y / 2.0), self.label, col);
        if self.selected && label_right > label_x {
            let y = rect.bottom() - 2.0;
            painter.line_segment([pos2(label_x, y), pos2(label_right, y)], Stroke::new(1.0, t.tab_text_active));
        }
        if !self.show_close {
            return None;
        }
        let cross = Rect::from_center_size(pos2(rect.left() + 10.0, rect.center().y), vec2(8.0, 8.0));
        let close = ui.interact(cross.expand(4.0), close_id, Sense::click());
        let stroke = Stroke::new(1.2, if close.hovered() { t.tab_text_active } else { t.tab_text });
        painter.line_segment([cross.left_top(), cross.right_bottom()], stroke);
        painter.line_segment([cross.right_top(), cross.left_bottom()], stroke);
        paint_widget_focus(painter, &close, t);
        Some(close)
    }
}

/// A tab dragged sideways changes places with a neighbour once the pointer passes its middle;
/// Escape puts it back. Returns (from, to) in the full document order (`first` is the index of
/// `tabs[0]`).
pub(crate) fn document_tab_drag(tabs: &[egui::Response], first: usize) -> Option<(usize, usize)> {
    for (i, tab) in tabs.iter().enumerate() {
        let index = first + i;
        let home = tab.id.with("drag-origin");
        let dragging = tab.dragged_by(egui::PointerButton::Primary);
        if !dragging && !tab.drag_stopped() {
            continue;
        }
        if tab.drag_started_by(egui::PointerButton::Primary) {
            tab.ctx.data_mut(|d| d.insert_temp(home, index));
        }
        let cancelled = tab.ctx.input(|input| input.key_pressed(egui::Key::Escape));
        if cancelled || tab.drag_stopped() {
            let origin = tab.ctx.data_mut(|d| d.remove_temp::<usize>(home));
            if cancelled && let Some(origin) = origin {
                if dragging {
                    tab.ctx.stop_dragging();
                }
                return Some((index, origin));
            }
            continue;
        }
        if let Some(pointer) = tab.interact_pointer_pos() {
            if i.checked_sub(1).and_then(|prev| tabs.get(prev)).is_some_and(|prev| pointer.x < prev.rect.center().x) {
                return Some((index, index.saturating_sub(1)));
            }
            if tabs.get(i + 1).is_some_and(|next| pointer.x > next.rect.center().x) {
                return Some((index, index + 1));
            }
        }
    }
    None
}

pub const WORKSPACES: [&str; 10] =
    ["Editing", "Assembly", "Color", "Effects", "Audio", "Captions and Graphics", "Lined Script", "Learning", "Review", "All Panels"];

/// The user's workspaces file, beside `preferences.json` in the data directory.
pub const WORKSPACES_FILE: &str = "workspaces.json";

/// Window ▸ Workspaces: the user's own workspaces and saved changes to the built-in ones, and the
/// workspace in use (reopened at launch).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkspacePrefs {
    pub saved: Vec<SavedWorkspace>,
    pub current: String,
    /// The layout in use when the app last closed (`name` is the workspace it belongs to): panel
    /// changes made without Save Changes to this Workspace come back at the next launch, as in
    /// Premiere (upstream #2421). Reset to Saved Layout still returns to the saved layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<SavedWorkspace>,
    /// Written once the built-in workspace is named `Lined Script` (upstream #2726; AutoCut named
    /// it `Script` and showed it as Lined Script). A file without it predates that: see
    /// [`WorkspacePrefs::name_lined_script`]. A missing field reads as false; new preferences
    /// start true.
    #[serde(default)]
    pub lined_script_builtin: bool,
}

impl Default for WorkspacePrefs {
    fn default() -> Self {
        Self { saved: Vec::new(), current: String::new(), last: None, lined_script_builtin: true }
    }
}

/// The user's own workspace saved as `Lined Script` before the built-in took that name.
pub const RENAMED_CUSTOM_LINED_SCRIPT: &str = "Lined Script (custom)";

/// A named layout. `layout` is a [`DockNode`] kept as JSON, so one unreadable entry (a panel a
/// newer version added) doesn't lose the others.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedWorkspace {
    pub name: String,
    pub layout: serde_json::Value,
    /// Kept raw for the same per-workspace failure isolation as the dock tree.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub floating: serde_json::Value,
}

impl SavedWorkspace {
    /// `layout` as an entry called `name`; a layout that does not validate is refused.
    pub fn new(name: &str, layout: &Layout) -> Result<Self, String> {
        layout.validate()?;
        let root = serde_json::to_value(&layout.root).map_err(|e| e.to_string())?;
        let floating = if layout.floating.is_empty() { serde_json::Value::Null } else { serde_json::to_value(&layout.floating).map_err(|e| e.to_string())? };
        Ok(Self { name: name.to_string(), layout: root, floating })
    }
}

impl WorkspacePrefs {
    pub fn load(path: &std::path::Path) -> Self {
        use std::io::Read as _;
        // Preferences are untrusted; bound reading before JSON can allocate from it.
        const MAX_BYTES: u64 = 4 * 1024 * 1024;
        let Some(bytes) = std::fs::File::open(path).ok().and_then(|file| {
            let mut bytes = Vec::new();
            file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() as u64 <= MAX_BYTES).then_some(bytes)
        }) else {
            return Self::default();
        };
        let mut prefs: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        prefs.name_lined_script();
        // A file still on upstream's retired `Script` (or AutoCut's, already migrated above when
        // unmarked) opens Lined Script; a saved `Script` is the user's own and stays theirs.
        if prefs.current == "Script" && !prefs.saved.iter().any(|entry| entry.name == "Script") {
            prefs.current = "Lined Script".into();
            if let Some(last) = prefs.last.as_mut().filter(|last| last.name == "Script") {
                last.name = prefs.current.clone();
            }
        }
        prefs
    }

    /// A file from before the built-in was named `Lined Script` (no marker):
    /// - the user's own workspace whose menu command is the built-in's new one
    ///   (`window.workspace.linedscript`: "Lined Script", or any name with that slug) keeps its
    ///   layout under a distinct name whose command is free, and stays current if it was
    ///   (upstream #2726);
    /// - AutoCut's built-in was named `Script` (never retired, as upstream's was in #5364), so a
    ///   saved `Script` is saved changes to the built-in: it, the current workspace and the
    ///   remembered layout take the new name.
    ///
    /// Preferences already marked are left alone.
    fn name_lined_script(&mut self) {
        if self.lined_script_builtin {
            return;
        }
        self.lined_script_builtin = true;
        let builtin = slug("Lined Script");
        if self.saved.iter().any(|entry| slug(&entry.name) == builtin) {
            let taken = |saved: &[SavedWorkspace], name: &str| saved.iter().any(|entry| slug(&entry.name) == slug(name));
            let mut name = RENAMED_CUSTOM_LINED_SCRIPT.to_string();
            let mut n = 2;
            while taken(&self.saved, &name) {
                name = format!("{RENAMED_CUSTOM_LINED_SCRIPT} {n}");
                n += 1;
            }
            for entry in self.saved.iter_mut().filter(|entry| slug(&entry.name) == builtin) {
                entry.name = name.clone();
            }
            if slug(&self.current) == builtin {
                self.current = name.clone();
            }
            if let Some(last) = self.last.as_mut().filter(|last| slug(&last.name) == builtin) {
                last.name = name;
            }
        }
        let old = slug("Script");
        for entry in self.saved.iter_mut().filter(|entry| slug(&entry.name) == old) {
            entry.name = "Lined Script".into();
        }
        if slug(&self.current) == old {
            self.current = "Lined Script".into();
        }
        if let Some(last) = self.last.as_mut().filter(|last| slug(&last.name) == old) {
            last.name = "Lined Script".into();
        }
    }
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, path)
    }
}

/// A workspace's command-id key: `Captions and Graphics` → `captionsandgraphics`.
pub fn slug(name: &str) -> String {
    name.to_ascii_lowercase().replace(' ', "")
}

pub fn is_builtin(name: &str) -> bool {
    WORKSPACES.contains(&name)
}

/// Every workspace, built-in and the user's own, in one alphabetical list (Premiere's Window ▸
/// Workspaces).
pub fn names(prefs: &WorkspacePrefs) -> Vec<String> {
    let mut v: Vec<String> = WORKSPACES.iter().map(|s| s.to_string()).collect();
    for s in &prefs.saved {
        if !v.contains(&s.name) {
            v.push(s.name.clone());
        }
    }
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// The workspace called `query` (any case, spaces optional).
pub fn find(prefs: &WorkspacePrefs, query: &str) -> Option<String> {
    names(prefs).into_iter().find(|n| slug(n) == slug(query))
}

/// The saved layout of a workspace: the user's saved version, else the built-in default.
pub fn saved_layout(prefs: &WorkspacePrefs, name: &str) -> DockNode {
    saved_docking(prefs, name).root
}

pub fn saved_docking(prefs: &WorkspacePrefs, name: &str) -> Layout {
    prefs.saved.iter().find(|saved| saved.name == name).and_then(read_saved).unwrap_or_else(|| Layout { root: workspace(name), floating: vec![] })
}

/// A saved entry's layout, or `None` when it does not read back or validate (an entry a newer
/// version wrote, or a damaged file): the caller falls back.
pub fn read_saved(saved: &SavedWorkspace) -> Option<Layout> {
    let mut layout = Layout {
        root: serde_json::from_value(saved.layout.clone()).ok()?,
        floating: if saved.floating.is_null() { vec![] } else { serde_json::from_value(saved.floating.clone()).ok()? },
    };
    if layout.floating.is_empty() {
        migrate_legacy_effects(&mut layout.root);
    }
    layout.validate().ok().map(|()| layout)
}

/// Older Effects workspaces stored the same Effect Controls panel twice: selected beside
/// Source, and an inactive duplicate beside Essential Graphics. Remove only that known
/// duplicate shape; unrelated malformed or ambiguous saved layouts still fail validation.
fn migrate_legacy_effects(root: &mut DockNode) {
    let Ok(shared) = crate::dock_shared::encode(root, &[]) else { return };
    if shared.panels().iter().filter(|panel| ***panel == PanelKind::EffectControls).count() != 2 {
        return;
    }
    fn selected_source(node: &DockNode) -> bool {
        match node {
            DockNode::Tabs { panels, active } => {
                panels.contains(&PanelKind::Source) && panels.contains(&PanelKind::AudioClipMixer) && panels.get(*active) == Some(&PanelKind::EffectControls)
            }
            DockNode::Split { a, b, .. } => selected_source(a) || selected_source(b),
        }
    }
    fn remove_inactive(node: &mut DockNode) {
        match node {
            DockNode::Tabs { panels, active } if panels.as_slice() == [PanelKind::EffectControls, PanelKind::EssentialGraphics] && *active == 1 => {
                panels.remove(0);
                *active = 0;
            }
            DockNode::Split { a, b, .. } => {
                remove_inactive(a);
                remove_inactive(b);
            }
            DockNode::Tabs { .. } => {}
        }
    }
    if selected_source(root) {
        remove_inactive(root);
    }
}

/// The default layout of a named workspace.
pub fn workspace(name: &str) -> DockNode {
    use PanelKind::*;
    use SplitSize::*;
    let bottom_editing = || hsplit(FixedA(64.0), tabs(&[Tools], 0), hsplit(FixedB(116.0), tabs(&[Timeline], 0), tabs(&[AudioMeters], 0)));
    match name {
        "Assembly" => vsplit(
            Ratio(0.52),
            hsplit(
                Ratio(0.46),
                tabs(&[Project, MediaBrowser, Libraries, Info, Effects, Markers, History], 0),
                hsplit(Ratio(0.5), tabs(&[Source, EffectControls, AudioClipMixer, Metadata], 0), tabs(&[Program], 0)),
            ),
            bottom_editing(),
        ),
        "Color" => hsplit(
            FixedB(340.0),
            vsplit(
                Ratio(0.58),
                hsplit(Ratio(0.42), tabs(&[LumetriScopes, Source, EffectControls], 0), tabs(&[Program], 0)),
                hsplit(Ratio(0.3), tabs(&[Project, Info, Markers, History], 0), bottom_editing()),
            ),
            tabs(&[LumetriColor, Effects], 0),
        ),
        "Effects" => hsplit(
            FixedB(320.0),
            vsplit(
                Ratio(0.5),
                hsplit(Ratio(0.5), tabs(&[Source, EffectControls, AudioClipMixer], 1), tabs(&[Program], 0)),
                hsplit(Ratio(0.3), tabs(&[Project, MediaBrowser, Info, Markers, History], 0), bottom_editing()),
            ),
            vsplit(Ratio(0.5), tabs(&[Effects], 0), tabs(&[EssentialGraphics], 0)),
        ),
        "Audio" => hsplit(
            FixedB(320.0),
            vsplit(
                Ratio(0.5),
                hsplit(Ratio(0.5), tabs(&[AudioTrackMixer, Source, AudioClipMixer, EffectControls], 0), tabs(&[Program], 0)),
                hsplit(Ratio(0.3), tabs(&[Project, MediaBrowser, Effects, Markers, History], 0), bottom_editing()),
            ),
            tabs(&[EssentialSound, TextToSpeech, GenerateAudio, Generate], 0),
        ),
        "Captions and Graphics" => hsplit(
            FixedB(330.0),
            vsplit(
                Ratio(0.5),
                hsplit(Ratio(0.4), tabs(&[Text, Source, EffectControls], 0), tabs(&[Program], 0)),
                hsplit(Ratio(0.3), tabs(&[Project, MediaBrowser, Libraries], 0), bottom_editing()),
            ),
            tabs(&[EssentialGraphics, Properties], 0),
        ),
        // Lined Script: the script fills the upper left, the monitors and the project beside it,
        // and the timeline across the bottom
        "Lined Script" => vsplit(
            Ratio(0.76),
            hsplit(Ratio(0.67), tabs(&[Script], 0), vsplit(Ratio(0.58), tabs(&[Source, Program, Text], 0), tabs(&[Project, MediaBrowser], 0))),
            bottom_editing(),
        ),
        "All Panels" => vsplit(
            Ratio(0.5),
            hsplit(
                Ratio(0.5),
                tabs(&[Source, EffectControls, AudioClipMixer, Metadata, LumetriScopes, Text], 0),
                hsplit(
                    Ratio(0.6),
                    tabs(&[Program], 0),
                    tabs(&[LumetriColor, EssentialGraphics, EssentialSound, TextToSpeech, GenerateAudio, Generate, Properties, AudioTrackMixer], 0),
                ),
            ),
            hsplit(Ratio(0.26), tabs(&[Project, MediaBrowser, Libraries, Info, Effects, Markers, History], 0), bottom_editing()),
        ),
        // Editing (default), Learning, Review — Premiere 26 factory layout:
        // top: Source group | Program | Properties; bottom: Project group | Tools | Timeline | Meters.
        _ => vsplit(
            Ratio(0.57),
            hsplit(
                FixedB(450.0),
                hsplit(Ratio(0.5), tabs(&[Source, EffectControls, AudioClipMixer, Metadata], 0), tabs(&[Program], 0)),
                tabs(&[Properties, EssentialGraphics, Text], 0),
            ),
            hsplit(
                Ratio(0.29),
                tabs(&[Project, MediaBrowser, Libraries, Info, Effects, Markers, History], 0),
                hsplit(FixedA(64.0), tabs(&[Tools], 0), hsplit(FixedB(116.0), tabs(&[Timeline], 0), tabs(&[AudioMeters], 0))),
            ),
        ),
    }
}

impl DockNode {
    /// Every panel in the tree.
    pub fn panels(&self, out: &mut Vec<PanelKind>) {
        match self {
            DockNode::Split { a, b, .. } => {
                a.panels(out);
                b.panels(out);
            }
            DockNode::Tabs { panels, .. } => out.extend(panels.iter().copied()),
        }
    }
    pub fn contains(&self, p: PanelKind) -> bool {
        let mut v = Vec::new();
        self.panels(&mut v);
        v.contains(&p)
    }
    /// Make `p` the active tab of its group. Returns false if not present.
    pub fn activate(&mut self, p: PanelKind) -> bool {
        crate::dock_shared::apply_tree(self, craft_ui::docking::Action::Activate { panel: p })
    }
    pub fn is_visible(&self, p: PanelKind) -> bool {
        match self {
            DockNode::Split { a, b, .. } => a.is_visible(p) || b.is_visible(p),
            DockNode::Tabs { panels, active } => panels.get(*active) == Some(&p),
        }
    }
    /// Close a panel (remove its tab; empty groups collapse their split).
    pub fn close(&mut self, p: PanelKind) {
        crate::dock_shared::apply_tree(self, craft_ui::docking::Action::Close { panel: p });
    }
    /// Put the Timeline panel back where the workspaces keep it (left of the audio meters) after
    /// it was closed, so opening a sequence always has somewhere to show it.
    pub fn restore_timeline(&mut self) {
        if self.contains(PanelKind::Timeline) {
            return;
        }
        fn beside_meters(n: &mut DockNode) -> bool {
            match n {
                DockNode::Split { a, b, .. } => beside_meters(a) || beside_meters(b),
                DockNode::Tabs { panels, .. } if panels.as_slice() == [PanelKind::AudioMeters] => {
                    *n = hsplit(SplitSize::FixedB(116.0), tabs(&[PanelKind::Timeline], 0), tabs(&[PanelKind::AudioMeters], 0));
                    true
                }
                DockNode::Tabs { .. } => false,
            }
        }
        if !beside_meters(self) {
            self.open_near(PanelKind::Timeline, PanelKind::Project);
        }
    }
    /// Add a panel as a tab next to `near` (or into the first group).
    pub fn open_near(&mut self, p: PanelKind, near: PanelKind) {
        if crate::dock_shared::encode(self, &[]).is_err() {
            return;
        }
        let anchor = [near, PanelKind::Project, PanelKind::Program].into_iter().find(|panel| self.contains(*panel)).or_else(|| {
            let mut panels = Vec::new();
            self.panels(&mut panels);
            panels.first().copied()
        });
        crate::dock_shared::apply_tree(self, craft_ui::docking::Action::Open { panel: p, anchor });
    }
}

/// A floating group retains the same panel identities as docked tabs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Floating {
    pub panels: Vec<PanelKind>,
    pub active: usize,
    /// [x, y, width, height] in logical points.
    pub rect: [f32; 4],
}

/// App persistence shape; all mutations pass through the shared docking model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub root: DockNode,
    #[serde(default)]
    pub floating: Vec<Floating>,
}

impl Layout {
    pub fn apply(&mut self, action: craft_ui::docking::Action<PanelKind>) -> Result<(), String> {
        crate::dock_shared::apply(self, action)
    }
    pub fn validate(&self) -> Result<(), String> {
        crate::dock_shared::encode(&self.root, &self.floating)?.validate().map_err(|error| error.to_string())
    }
    pub fn contains(&self, panel: PanelKind) -> bool {
        self.root.contains(panel) || self.floating.iter().any(|group| group.panels.contains(&panel))
    }
}

/// One laid-out tab group.
pub struct Group {
    pub path: String,
    pub rect: Rect,
    pub content: Rect,
    pub panels: Vec<PanelKind>,
    pub active: usize,
}

/// Actions produced by interacting with the dock chrome.
#[derive(Debug, Clone, PartialEq)]
pub enum DockAction {
    Activate(PanelKind),
    BeginDrag(PanelKind),
    Focus(PanelKind),
    Close(PanelKind),
    PanelMenu(PanelKind, egui::Pos2),
    /// A sequence tab of the Timeline panel was clicked / closed (project item id).
    OpenSequence(u64),
    CloseSequence(u64),
    /// A sequence tab was dragged past a neighbour: its new place among the sequence tabs.
    MoveSequence(u64, usize),
}

/// Lay out the tree into group rects (with `gap` gutters) and handle gutter dragging.
pub fn layout(ui: &mut egui::Ui, node: &mut DockNode, rect: Rect, t: &Tokens, path: &str, out: &mut Vec<Group>, reg: &mut crate::automation::Registry) {
    let mut actions = Vec::new();
    layout_with_actions(ui, node, rect, t, path, out, reg, &mut actions);
    for action in actions {
        crate::dock_shared::apply_tree(node, action);
    }
}

/// Lay out chrome while returning mutations for the application's UI command route.
pub fn layout_with_actions(
    ui: &mut egui::Ui,
    node: &mut DockNode,
    rect: Rect,
    t: &Tokens,
    path: &str,
    out: &mut Vec<Group>,
    reg: &mut crate::automation::Registry,
    actions: &mut Vec<craft_ui::docking::Action<PanelKind>>,
) {
    layout_inner(ui, node, rect, t, path, &[], out, reg, actions);
}

fn layout_inner(
    ui: &mut egui::Ui,
    node: &mut DockNode,
    rect: Rect,
    t: &Tokens,
    path: &str,
    tree_path: &[bool],
    out: &mut Vec<Group>,
    reg: &mut crate::automation::Registry,
    actions: &mut Vec<craft_ui::docking::Action<PanelKind>>,
) {
    match node {
        DockNode::Tabs { panels, active } => {
            let tab_h = if panels.len() == 1 && panels[0].compact() { 8.0 } else { t.tab_h };
            let content = Rect::from_min_max(pos2(rect.min.x, rect.min.y + tab_h), rect.max);
            out.push(Group { path: path.to_string(), rect, content, panels: panels.clone(), active: *active });
        }
        DockNode::Split { vertical, size, a, b } => {
            let axis = if *vertical { SplitAxis::Vertical } else { SplitAxis::Horizontal };
            let Some(split) = split_rect(rect, axis, size.shared(), t.gap, 20.0) else { return };
            let id = egui::Id::new(("dock-gutter", path.to_string()));
            let handle_style = ResizeHandleStyle { hovered: t.focus.gamma_multiply(0.4), dragged: t.focus.gamma_multiply(0.9), focused: t.focus };
            let label = if *vertical { tl!("Height:") } else { tl!("Width:") };
            let response = ResizeHandle::new(id, axis, split.divider, label, handle_style).value(split.first_size(), 0.0..=split.available()).show(ui);
            reg.add_response(&format!("dock.gutter.{path}"), &response.response, "gutter");
            if response.delta != 0.0
                && let Some(resized) = split.resized(size.shared(), response.delta, 40.0)
            {
                actions.push(craft_ui::docking::Action::ResizeSplit { path: tree_path.to_vec(), size: resized });
            }
            let mut first_path = tree_path.to_vec();
            first_path.push(false);
            let mut second_path = tree_path.to_vec();
            second_path.push(true);
            layout_inner(ui, a, split.first, t, &format!("{path}a"), &first_path, out, reg, actions);
            layout_inner(ui, b, split.second, t, &format!("{path}b"), &second_path, out, reg, actions);
        }
    }
}

/// Draw a group's frame + tab strip. Returns actions (tab clicks, panel menu, focus).
/// The sequences open in the Timeline panel, in tab order: `(project item id, name)`.
#[derive(Debug, Clone, Default)]
pub struct SeqTabs {
    pub open: Vec<(u64, String)>,
    pub active: Option<u64>,
}

pub fn draw_group_chrome(
    ui: &mut egui::Ui,
    g: &Group,
    focused: PanelKind,
    seqs: &SeqTabs,
    t: &Tokens,
    reg: &mut crate::automation::Registry,
) -> Vec<DockAction> {
    let chrome = draw_group_chrome_details(ui, g, seqs, t, reg);
    paint_group_focus(ui, g, focused, t);
    chrome.actions
}

#[derive(Default)]
pub struct Chrome {
    pub actions: Vec<DockAction>,
    pub tabs: Vec<(PanelKind, Rect)>,
}

pub fn draw_group_chrome_details(ui: &mut egui::Ui, g: &Group, seqs: &SeqTabs, t: &Tokens, reg: &mut crate::automation::Registry) -> Chrome {
    let mut actions = Vec::new();
    let mut tab_rects: Vec<(PanelKind, Rect)> = Vec::new();
    let painter = ui.painter().clone();
    painter.rect_filled(g.rect, t.radius, t.panel_bg);
    let active_panel = g.panels.get(g.active).copied();
    let compact = g.panels.len() == 1 && g.panels[0].compact();
    // A narrow header grip moves the entire panel, including Timeline panels whose tabs
    // separately reorder open sequences.
    if let Some(panel) = active_panel {
        let grip = Rect::from_min_size(g.rect.min, vec2(if compact { g.rect.width() } else { 10.0 }, if compact { 8.0 } else { t.tab_h }));
        let response = ui.interact(grip, egui::Id::new(("panel-drag", g.path.clone())), Sense::drag());
        reg.add_response(&format!("panel.drag.{}", panel.id()), &response, "Move panel");
        if response.drag_started() {
            actions.push(DockAction::BeginDrag(panel));
        }
    }
    if compact {
        // grip dots
        let c = pos2(g.rect.center().x, g.rect.min.y + 4.0);
        for dx in [-4.0, 0.0, 4.0] {
            painter.circle_filled(c + vec2(dx, 0.0), 1.0, t.text_faint);
        }
    } else {
        let strip = Rect::from_min_size(g.rect.min, vec2(g.rect.width(), t.tab_h));
        // the Timeline panel shows one tab per open sequence (its own tab names the sequence)
        struct Tab {
            panel: PanelKind,
            seq: Option<u64>,
            title: String,
            active: bool,
        }
        let mut tabs: Vec<Tab> = Vec::new();
        for (i, p) in g.panels.iter().enumerate() {
            let active = i == g.active;
            if *p == PanelKind::Timeline && active && !seqs.open.is_empty() {
                tabs.extend(seqs.open.iter().map(|(id, name)| Tab { panel: *p, seq: Some(*id), title: name.clone(), active: seqs.active == Some(*id) }));
            } else if *p == PanelKind::Timeline {
                let name = seqs.open.iter().find(|(id, _)| seqs.active == Some(*id)).map(|(_, n)| n.clone());
                tabs.push(Tab { panel: *p, seq: None, title: name.unwrap_or_else(|| tl!("Timeline: (no sequences)").into()), active });
            } else {
                tabs.push(Tab { panel: *p, seq: None, title: crate::i18n::t(p.title()).to_string(), active });
            }
        }
        let activate = |tab: &Tab, actions: &mut Vec<DockAction>| match tab.seq {
            Some(id) => actions.push(DockAction::OpenSequence(id)),
            None => actions.push(DockAction::Activate(tab.panel)),
        };
        let active_at = tabs.iter().position(|tab| tab.active).unwrap_or(0);
        let text_y = strip.min.y + 16.0;
        // Which tabs fit. The active tab is always shown: tabs before it are left out until it
        // fits, then as many after it as there is room for. Tabs that are left out are reached
        // through the » list at the right end of the strip.
        let widths: Vec<f32> = tabs
            .iter()
            .map(|tab| {
                let label = painter.layout_no_wrap(tab.title.clone(), Tokens::ui(12.0), t.tab_text).size().x;
                label + 16.0 + if tab.active { 20.0 } else { 0.0 } + if tab.active && tab.seq.is_some() { 16.0 } else { 0.0 }
            })
            .collect();
        let span = |from: usize, to: usize| widths.get(from..=to).map_or(0.0, |w| w.iter().sum::<f32>() + 8.0 * w.len() as f32);
        let room = strip.width() - 12.0;
        let all_fit = span(0, tabs.len().saturating_sub(1)) <= room;
        let room = if all_fit { room } else { room - 24.0 };
        let mut first = 0;
        while first < active_at && span(first, active_at) > room {
            first += 1;
        }
        let mut last = active_at.max(first);
        while last + 1 < tabs.len() && span(first, last + 1) <= room {
            last += 1;
        }
        let list_id = egui::Id::new(("tab-list", g.path.clone()));
        let more = (!all_fit).then(|| Rect::from_min_size(pos2(strip.max.x - 22.0, strip.min.y + 6.0), vec2(18.0, 20.0)));
        let mut list_opened = false;
        if let Some(r) = more {
            let resp = ui.interact(r, egui::Id::new(("tab-overflow", g.path.clone())), Sense::click());
            let name = if g.panels.contains(&PanelKind::Timeline) { "timeline.tabs.more".to_string() } else { format!("panel.tabs.more.{}", g.path) };
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, resp.enabled(), "more tabs"));
            reg.add_response(&name, &resp, "more tabs");
            let c = if resp.hovered() { t.tab_text_active } else { t.tab_text };
            icons::paint(&painter, r.shrink(4.0).translate(vec2(-2.0, 0.0)), Icon::ChevronRight, c);
            icons::paint(&painter, r.shrink(4.0).translate(vec2(2.0, 0.0)), Icon::ChevronRight, c);
            paint_widget_focus(&painter, &resp, t);
            if resp.clicked() {
                let open = ui.ctx().data(|d| d.get_temp::<bool>(list_id)).unwrap_or(false);
                ui.ctx().data_mut(|d| d.insert_temp(list_id, !open));
                list_opened = !open;
            }
        }
        // The wheel over the strip steps through the tabs: down = next, up = previous, one tab
        // per wheel notch (trackpad scrolling adds up to a notch first), stopping at the ends.
        let wheel_id = egui::Id::new(("tab-wheel", g.path.clone()));
        if ui.rect_contains_pointer(strip) && !tabs.is_empty() {
            const NOTCH: f32 = 40.0;
            let total = ui.ctx().data(|d| d.get_temp::<f32>(wheel_id)).unwrap_or(0.0) + crate::panels::timeline::wheel_input(ui.ctx()).delta.y;
            let steps = (total / NOTCH).trunc();
            ui.ctx().data_mut(|d| d.insert_temp(wheel_id, total - steps * NOTCH));
            let to = (active_at as i64).saturating_sub(steps as i64).clamp(0, tabs.len() as i64 - 1) as usize;
            if let Some(tab) = tabs.get(to).filter(|_| to != active_at) {
                activate(tab, &mut actions);
                actions.push(DockAction::Focus(tab.panel));
            }
        } else {
            ui.ctx().data_mut(|d| d.remove::<f32>(wheel_id));
        }
        let mut x = strip.min.x + 12.0;
        // sequence tabs as drawn (for dragging one past its neighbours), and the one being dragged
        let mut seq_rects: Vec<(u64, Rect)> = Vec::new();
        let mut dragged: Option<u64> = None;
        for (i, tab) in tabs.iter().enumerate().take(last + 1).skip(first) {
            let p = &tab.panel;
            let is_active = tab.active;
            let galley = painter.layout_no_wrap(tab.title.clone(), Tokens::ui(12.0), if is_active { t.tab_text_active } else { t.tab_text });
            let close_w = if is_active && tab.seq.is_some() { 16.0 } else { 0.0 };
            let w = widths.get(i).copied().unwrap_or(0.0);
            let tab_rect = Rect::from_min_size(pos2(x, strip.min.y), vec2(w, t.tab_h));
            // a sequence tab keeps its identity when the tabs are reordered under the pointer
            let resp = match tab.seq {
                Some(id) => ui.interact(tab_rect, egui::Id::new(("tab-seq", g.path.clone(), id)), Sense::click_and_drag()),
                None => ui.interact(tab_rect, egui::Id::new(("tab", g.path.clone(), i)), Sense::click_and_drag()),
            };
            if tab.seq.is_none() && resp.drag_started() {
                actions.push(DockAction::BeginDrag(*p));
            }
            if let Some((_, rect)) = tab_rects.iter_mut().find(|(panel, _)| panel == p) {
                *rect = rect.union(tab_rect);
            } else {
                tab_rects.push((*p, tab_rect));
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, resp.enabled(), is_active, &tab.title));
            ui.ctx().accesskit_node_builder(resp.id, |node| {
                node.set_role(egui::accesskit::Role::Tab);
                node.set_selected(is_active);
            });
            paint_widget_focus(&painter, &resp, t);
            if let Some(id) = tab.seq {
                seq_rects.push((id, tab_rect));
                if resp.dragged() {
                    dragged = Some(id);
                }
                // Escape puts a dragged tab back where it was (egui ends the drag on Escape, #580)
                let home = egui::Id::new(("tab-seq-home", id));
                if resp.drag_started()
                    && let Some(at) = seqs.open.iter().position(|(s, _)| *s == id)
                {
                    ui.data_mut(|d| d.insert_temp(home, at));
                }
                if resp.drag_stopped()
                    && let Some(at) = ui.data_mut(|d| d.remove_temp::<usize>(home))
                    && ui.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    actions.push(DockAction::MoveSequence(id, at));
                }
            }
            if let Some(id) = tab.seq {
                reg.add_response(&format!("timeline.tab.{id}"), &resp, &tab.title);
            }
            if tab.seq.is_none() || is_active {
                reg.add_response(&format!("panel.tab.{}", p.id()), &resp, p.title());
            }
            let label_x = tab_rect.min.x + 8.0 + close_w;
            let label_w = galley.size().x;
            let col = if is_active || resp.hovered() { t.tab_text_active } else { t.tab_text };
            painter.galley_with_override_text_color(pos2(label_x, text_y - galley.size().y / 2.0), galley, col);
            let mut closed = false;
            if let Some(id) = tab.seq.filter(|_| is_active) {
                // × closes the sequence's tab (the sequence stays in the project)
                let cr = Rect::from_center_size(pos2(tab_rect.min.x + 10.0, text_y), vec2(8.0, 8.0));
                let cresp = ui.interact(cr.expand(4.0), egui::Id::new(("tab-close", g.path.clone(), id)), Sense::click());
                cresp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, cresp.enabled(), "close sequence"));
                reg.add_response(&format!("timeline.tab.{id}.close"), &cresp, "close sequence");
                let cc = if cresp.hovered() { t.tab_text_active } else { t.tab_text };
                painter.line_segment([cr.left_top(), cr.right_bottom()], Stroke::new(1.2, cc));
                painter.line_segment([cr.right_top(), cr.left_bottom()], Stroke::new(1.2, cc));
                paint_widget_focus(&painter, &cresp, t);
                if cresp.clicked() {
                    actions.push(DockAction::CloseSequence(id));
                    closed = true;
                }
            }
            if is_active {
                let mr = Rect::from_center_size(pos2(label_x + label_w + 12.0, text_y), vec2(12.0, 10.0));
                let mresp = ui.interact(mr.expand(3.0), egui::Id::new(("tab-menu", g.path.clone())), Sense::click());
                mresp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, mresp.enabled(), "panel menu"));
                reg.add_response(&format!("panel.menu.{}", p.id()), &mresp, "panel menu");
                let mc = if mresp.hovered() { t.tab_text_active } else { t.tab_text };
                icons::paint(&painter, Rect::from_center_size(mr.center(), vec2(16.0, 16.0)), Icon::Hamburger, mc);
                // 1 pt underline spanning label + ≡, 23 pt below the frame top
                let uy = strip.min.y + 23.0;
                painter.line_segment([pos2(label_x, uy), pos2(mr.max.x, uy)], Stroke::new(1.0, t.tab_text_active));
                paint_widget_focus(&painter, &mresp, t);
                if mresp.clicked() {
                    actions.push(DockAction::PanelMenu(*p, mr.left_bottom()));
                }
            }
            if (resp.clicked() || resp.drag_started()) && !closed {
                activate(tab, &mut actions);
                actions.push(DockAction::Focus(*p));
            }
            // a right-click shows the tab and opens its panel menu (as in Premiere)
            if resp.secondary_clicked() {
                activate(tab, &mut actions);
                actions.push(DockAction::Focus(*p));
                let at = resp.interact_pointer_pos().unwrap_or(tab_rect.left_bottom());
                actions.push(DockAction::PanelMenu(*p, at));
            }
            if resp.middle_clicked() {
                // a sequence tab closes its sequence; the Timeline panel itself stays
                match tab.seq.or(seqs.active.filter(|_| *p == PanelKind::Timeline)) {
                    Some(id) => actions.push(DockAction::CloseSequence(id)),
                    None => actions.push(DockAction::Close(*p)),
                }
            }
            x += w + 8.0;
        }
        // Dragging a sequence tab sideways: it changes places with a neighbour when the pointer
        // passes that neighbour's middle.
        if let Some(id) = dragged
            && let Some(px) = ui.input(|i| i.pointer.latest_pos()).map(|p| p.x)
            && let Some(at) = seq_rects.iter().position(|(s, _)| *s == id)
            && let Some(index) = seqs.open.iter().position(|(s, _)| *s == id)
        {
            let before = at.checked_sub(1).and_then(|k| seq_rects.get(k));
            let after = seq_rects.get(at + 1);
            if before.is_some_and(|(_, r)| px < r.center().x) {
                actions.push(DockAction::MoveSequence(id, index.saturating_sub(1)));
            } else if after.is_some_and(|(_, r)| px > r.center().x) {
                actions.push(DockAction::MoveSequence(id, index + 1));
            }
        }
        // the » list: every tab of the group, the shown one ticked
        let list_open = ui.ctx().data(|d| d.get_temp::<bool>(list_id)).unwrap_or(false);
        if let Some(r) = more.filter(|_| list_open) {
            let mut picked = None;
            let area = egui::Area::new(list_id.with("area")).order(egui::Order::Foreground).pivot(Align2::RIGHT_TOP).fixed_pos(r.right_bottom()).show(
                ui.ctx(),
                |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(160.0);
                        // many open sequences: the list scrolls instead of leaving the window
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            for tab in &tabs {
                                let label = if tab.active { format!("✓ {}", tab.title) } else { tab.title.clone() };
                                let resp = ui.button(label);
                                match tab.seq {
                                    Some(id) => reg.add_response(&format!("timeline.tabs.list.{id}"), &resp, &tab.title),
                                    None => reg.add_response(&format!("panel.tabs.list.{}", tab.panel.id()), &resp, &tab.title),
                                }
                                if resp.clicked() {
                                    picked = Some(tab);
                                }
                            }
                        });
                    });
                },
            );
            if let Some(tab) = picked {
                activate(tab, &mut actions);
                actions.push(DockAction::Focus(tab.panel));
            }
            if picked.is_some() || (!list_opened && area.response.clicked_elsewhere()) {
                ui.ctx().data_mut(|d| d.remove::<bool>(list_id));
            }
        } else if list_open {
            ui.ctx().data_mut(|d| d.remove::<bool>(list_id));
        }
    }
    // Activating presses focus their tab immediately, rather than the group's old active panel.
    // Otherwise entering an inspector can briefly reactivate a stale Project/Timeline selection.
    // Middle-click closes a tab, so it keeps the active panel as the focus target.
    if let Some(p) = active_panel
        && ui.rect_contains_pointer(g.rect)
        && ui.input(|i| i.pointer.any_pressed())
    {
        let panel = ui
            .input(|i| i.pointer.interact_pos().filter(|_| i.pointer.primary_pressed() || i.pointer.secondary_pressed()))
            .and_then(|pos| tab_rects.iter().find(|(_, rect)| rect.contains(pos)).map(|(panel, _)| *panel))
            .unwrap_or(p);
        actions.push(DockAction::Focus(panel));
    }
    Chrome { actions, tabs: tab_rects }
}

/// Paint once after the group's contents so child backgrounds cannot hide its focus (#1075).
pub(crate) fn paint_group_focus(ui: &egui::Ui, group: &Group, focused: PanelKind, tokens: &Tokens) {
    if group.panels.get(group.active).copied() == Some(focused) {
        ui.painter().rect_stroke(group.rect, 0.0, Stroke::new(1.0, tokens.focus), StrokeKind::Inside);
    }
}

fn paint_widget_focus(painter: &egui::Painter, response: &egui::Response, tokens: &Tokens) {
    if response.has_focus() {
        painter.rect_stroke(response.rect.shrink(2.0), 2.0, Stroke::new(1.5, tokens.focus), StrokeKind::Inside);
    }
}

/// Placeholder body for panels that are not implemented yet.
pub fn placeholder(ui: &mut egui::Ui, rect: Rect, t: &Tokens, text: &str) {
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, Tokens::ui(12.0), t.text_faint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_legacy_workspace_sharing_the_lined_script_command_gets_a_free_one() {
        let saved = |name: &str| SavedWorkspace { name: name.into(), ..Default::default() };
        // A legacy custom "linedscript" shares the built-in's command id, and the first suffixed
        // name's command is taken by "lined script (custom)".
        let mut prefs = WorkspacePrefs {
            saved: vec![saved("linedscript"), saved("lined script (custom)")],
            current: "linedscript".into(),
            last: Some(saved("linedscript")),
            lined_script_builtin: false,
        };
        prefs.name_lined_script();
        let names: Vec<&str> = prefs.saved.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["Lined Script (custom) 2", "lined script (custom)"]);
        assert_eq!(prefs.current, "Lined Script (custom) 2");
        assert_eq!(prefs.last.as_ref().map(|last| last.name.as_str()), Some("Lined Script (custom) 2"));
        let slugs: std::collections::HashSet<String> = prefs.saved.iter().map(|entry| slug(&entry.name)).collect();
        assert_eq!(slugs.len(), 2, "every saved workspace keeps its own menu command");
        assert!(!slugs.contains(&slug("Lined Script")), "the built-in's command is free");
        // Marked preferences are left alone, including saved changes to the built-in.
        let mut marked = WorkspacePrefs { saved: vec![saved("Lined Script")], current: "Lined Script".into(), last: None, lined_script_builtin: true };
        marked.name_lined_script();
        assert_eq!(marked.saved[0].name, "Lined Script");
    }

    /// AutoCut named the built-in `Script`: a workspaces file written before it was renamed keeps
    /// its saved changes to it, and reopens in it, under the new name. A user's own `Lined Script`
    /// from then becomes `Lined Script (custom)` first.
    #[test]
    fn autocuts_script_workspace_reopens_as_lined_script_with_its_saved_changes() {
        let dir = std::env::temp_dir().join(format!("filmcraft-ws-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(WORKSPACES_FILE);
        let layout = serde_json::to_value(workspace("Editing")).unwrap();
        let old = serde_json::json!({
            "saved": [{"name": "Script", "layout": layout}, {"name": "Lined Script", "layout": layout}],
            "current": "Script",
            "last": {"name": "Script", "layout": layout}
        });
        std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let prefs = WorkspacePrefs::load(&path);
        let names: Vec<&str> = prefs.saved.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["Lined Script", RENAMED_CUSTOM_LINED_SCRIPT]);
        assert_eq!(prefs.current, "Lined Script");
        assert_eq!(prefs.last.as_ref().map(|last| last.name.as_str()), Some("Lined Script"));
        assert!(prefs.lined_script_builtin);
        // written back marked, it is read as it is: a custom `Script` made later stays the user's
        prefs.save(&path).unwrap();
        let mut marked = WorkspacePrefs::load(&path);
        marked.saved.push(SavedWorkspace { name: "Script".into(), layout: layout.clone(), floating: serde_json::Value::Null });
        marked.save(&path).unwrap();
        let again = WorkspacePrefs::load(&path);
        assert!(again.saved.iter().any(|entry| entry.name == "Script"));
        assert_eq!(again.current, "Lined Script");
        assert!(is_builtin("Lined Script") && !is_builtin("Script"));
        assert!(workspace("Lined Script").is_visible(PanelKind::Script), "the built-in shows the script");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn split_first_never_panics_on_tiny_areas() {
        let split_first = |size: SplitSize, avail: f32| {
            split_rect(Rect::from_min_size(egui::Pos2::ZERO, vec2(avail, 100.0)), SplitAxis::Horizontal, size.shared(), 0.0, 20.0).unwrap().first_size()
        };
        for avail in [0.0, 1.0, 15.0, 20.0, 35.0, 39.9, 40.0, 100.0, 2000.0] {
            for size in [
                SplitSize::Ratio(0.0),
                SplitSize::Ratio(0.5),
                SplitSize::Ratio(1.0),
                SplitSize::FixedA(300.0),
                SplitSize::FixedB(300.0),
                SplitSize::FixedA(0.0),
            ] {
                let f = split_first(size, avail);
                assert!((0.0..=avail).contains(&f), "{size:?} in {avail}: {f}");
            }
        }
        assert_eq!(split_first(SplitSize::FixedA(300.0), 1000.0), 300.0);
        assert_eq!(split_first(SplitSize::FixedB(300.0), 1000.0), 700.0);
        assert_eq!(split_first(SplitSize::Ratio(0.0), 1000.0), 20.0);
    }

    #[test]
    fn workspaces_contain_core_panels() {
        for w in WORKSPACES {
            let d = workspace(w);
            assert!(d.contains(PanelKind::Timeline), "{w}");
            assert!(d.contains(PanelKind::Program), "{w}");
        }
    }

    #[test]
    fn close_and_open() {
        let mut d = workspace("Editing");
        d.close(PanelKind::Metadata);
        assert!(!d.contains(PanelKind::Metadata));
        d.open_near(PanelKind::LumetriColor, PanelKind::Program);
        assert!(d.is_visible(PanelKind::LumetriColor));
        let s = serde_json::to_string(&d).unwrap();
        let back: DockNode = serde_json::from_str(&s).unwrap();
        assert_eq!(back, d);
    }

    /// #284: with Project and Program closed (or every panel closed) a panel still opens.
    #[test]
    fn open_near_falls_back_to_the_first_group() {
        let mut d = workspace("Editing");
        let mut all = Vec::new();
        d.panels(&mut all);
        for p in all {
            d.close(p);
        }
        assert_eq!(d, DockNode::Tabs { panels: vec![], active: 0 });
        d.open_near(PanelKind::Program, PanelKind::Project);
        assert!(d.is_visible(PanelKind::Program));
        d.restore_timeline();
        assert!(d.is_visible(PanelKind::Timeline));
        // a tree without Project or Program: the panel joins the first group
        let mut d = hsplit(SplitSize::Ratio(0.5), tabs(&[PanelKind::Effects], 0), tabs(&[PanelKind::Markers], 0));
        d.open_near(PanelKind::Info, PanelKind::Source);
        assert!(d.is_visible(PanelKind::Info));
        assert_eq!(d, hsplit(SplitSize::Ratio(0.5), tabs(&[PanelKind::Effects, PanelKind::Info], 1), tabs(&[PanelKind::Markers], 0)));
    }
}
