use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gles_git::LineChangeKind;
use gpui::App;
use gpui_component::ActiveTheme as _;
use gpui_component::input::{LineDecoration, LineDecorationProvider};
use parking_lot::RwLock;

use crate::icons::GlesIcon;

/// 在代码编辑器行号旁绘制 Git 变更标记：
/// - 蓝色加号 (`+`) 表示新增
/// - 淡紫竖线 (`|`) 表示修改
/// - 珊瑚红减号 (`-`) 表示删除
///
/// 颜色直接从当前主题读取，切换深浅或外部主题时实时生效。
#[derive(Clone, Default)]
pub(super) struct GitGutterStore {
    markers: Arc<RwLock<HashMap<usize, LineChangeKind>>>,
}

impl GitGutterStore {
    pub(super) fn set_markers(&self, next: HashMap<usize, LineChangeKind>) {
        *self.markers.write() = next;
    }

    pub(super) fn snapshot(&self) -> HashMap<usize, LineChangeKind> {
        self.markers.read().clone()
    }
}

pub(super) struct GitGutterProvider {
    store: GitGutterStore,
}

impl GitGutterProvider {
    pub(super) fn new(store: GitGutterStore) -> Self {
        Self { store }
    }
}

impl LineDecorationProvider for GitGutterProvider {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let map = self.store.markers.read();
        if map.is_empty() {
            return Vec::new();
        }
        let theme = cx.theme();
        let added = theme.colors.blue;
        let modified = theme.colors.magenta;
        let deleted = theme.colors.red;

        let mut out = Vec::new();
        for row in rows {
            if let Some(kind) = map.get(&row) {
                let (icon, color) = match kind {
                    LineChangeKind::Added => (GlesIcon::GutterAdded.path(), added),
                    LineChangeKind::Modified => (GlesIcon::GutterModified.path(), modified),
                    LineChangeKind::Deleted => (GlesIcon::GutterDeleted.path(), deleted),
                };
                out.push(LineDecoration::new(row).with_gutter_icon(icon, color));
            }
        }
        out
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}
