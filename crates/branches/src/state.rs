use malus_de_common::config::{BranchesConfig, IconGridMetrics};
use std::path::PathBuf;

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Icons,
    List,
    Columns,
    Gallery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    Name,
    Kind,
    DateLastOpened,
    DateAdded,
    DateModified,
    DateCreated,
    Size,
    Tags,
}

impl SortBy {
    pub fn as_str(self) -> &'static str {
        match self {
            SortBy::Name => "name",
            SortBy::Kind => "kind",
            SortBy::DateLastOpened => "date_last_opened",
            SortBy::DateAdded => "date_added",
            SortBy::DateModified => "date",
            SortBy::DateCreated => "date_created",
            SortBy::Size => "size",
            SortBy::Tags => "tags",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "kind" => SortBy::Kind,
            "date_last_opened" => SortBy::DateLastOpened,
            "date_added" => SortBy::DateAdded,
            "date" | "date_modified" => SortBy::DateModified,
            "date_created" => SortBy::DateCreated,
            "size" => SortBy::Size,
            "tags" => SortBy::Tags,
            _ => SortBy::Name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupBy {
    #[default]
    None,
    Name,
    Kind,
    Application,
    DateLastOpened,
    DateAdded,
    DateModified,
    DateCreated,
    Size,
    Tags,
}

impl GroupBy {
    pub fn as_str(self) -> &'static str {
        match self {
            GroupBy::None => "none",
            GroupBy::Name => "name",
            GroupBy::Kind => "kind",
            GroupBy::Application => "application",
            GroupBy::DateLastOpened => "date_last_opened",
            GroupBy::DateAdded => "date_added",
            GroupBy::DateModified => "date",
            GroupBy::DateCreated => "date_created",
            GroupBy::Size => "size",
            GroupBy::Tags => "tags",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "name" => GroupBy::Name,
            "kind" => GroupBy::Kind,
            "application" => GroupBy::Application,
            "date_last_opened" => GroupBy::DateLastOpened,
            "date_added" => GroupBy::DateAdded,
            "date" | "date_modified" => GroupBy::DateModified,
            "date_created" => GroupBy::DateCreated,
            "size" => GroupBy::Size,
            "tags" => GroupBy::Tags,
            _ => GroupBy::None,
        }
    }

    pub fn to_sort_by(self) -> Option<SortBy> {
        match self {
            GroupBy::None | GroupBy::Application => None,
            GroupBy::Name => Some(SortBy::Name),
            GroupBy::Kind => Some(SortBy::Kind),
            GroupBy::DateLastOpened => Some(SortBy::DateLastOpened),
            GroupBy::DateAdded => Some(SortBy::DateAdded),
            GroupBy::DateModified => Some(SortBy::DateModified),
            GroupBy::DateCreated => Some(SortBy::DateCreated),
            GroupBy::Size => Some(SortBy::Size),
            GroupBy::Tags => Some(SortBy::Tags),
        }
    }

    #[allow(dead_code)]
    pub fn from_sort_by(sort_by: SortBy) -> Self {
        match sort_by {
            SortBy::Name => GroupBy::Name,
            SortBy::Kind => GroupBy::Kind,
            SortBy::DateLastOpened => GroupBy::DateLastOpened,
            SortBy::DateAdded => GroupBy::DateAdded,
            SortBy::DateModified => GroupBy::DateModified,
            SortBy::DateCreated => GroupBy::DateCreated,
            SortBy::Size => GroupBy::Size,
            SortBy::Tags => GroupBy::Tags,
        }
    }

    pub fn is_active(self) -> bool {
        !matches!(self, GroupBy::None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

impl SortOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            SortOrder::Ascending => "asc",
            SortOrder::Descending => "desc",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "desc" => SortOrder::Descending,
            _ => SortOrder::Ascending,
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct AppState {
    pub current_path: PathBuf,
    pub history_back: Vec<PathBuf>,
    pub history_forward: Vec<PathBuf>,
    pub show_hidden: bool,
    pub view_mode: ViewMode,
    pub sort_by: SortBy,
    pub sort_order: SortOrder,
    pub split_view_active: bool,
    pub search_query: String,
    pub search_recursive: bool,
    pub icon_size: i32,
    pub grid_spacing: i32,
}

impl AppState {
    pub fn new(initial_path: PathBuf) -> Self {
        let cfg = BranchesConfig::load();
        Self {
            current_path: initial_path,
            history_back: Vec::new(),
            history_forward: Vec::new(),
            show_hidden: cfg.show_hidden,
            view_mode: ViewMode::Icons,
            sort_by: SortBy::Name,
            sort_order: SortOrder::Ascending,
            split_view_active: false,
            search_query: String::new(),
            search_recursive: false,
            icon_size: cfg.clamped_icon_size(),
            grid_spacing: cfg.clamped_grid_spacing(),
        }
    }

    #[allow(dead_code)]
    pub fn icon_grid_metrics(&self) -> IconGridMetrics {
        IconGridMetrics::from_icon_size(self.icon_size, self.grid_spacing)
    }

    pub fn navigate_to(&mut self, target: PathBuf) -> bool {
        if target == self.current_path {
            return false;
        }
        self.history_back.push(self.current_path.clone());
        self.history_forward.clear();
        self.current_path = target;
        true
    }

    pub fn can_go_back(&self) -> bool {
        !self.history_back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.history_forward.is_empty()
    }

    pub fn go_back(&mut self) -> Option<PathBuf> {
        if let Some(prev) = self.history_back.pop() {
            self.history_forward.push(self.current_path.clone());
            self.current_path = prev.clone();
            Some(prev)
        } else {
            None
        }
    }

    pub fn go_forward(&mut self) -> Option<PathBuf> {
        if let Some(next) = self.history_forward.pop() {
            self.history_back.push(self.current_path.clone());
            self.current_path = next.clone();
            Some(next)
        } else {
            None
        }
    }

    pub fn go_up(&mut self) -> Option<PathBuf> {
        if let Some(parent) = self.current_path.parent().map(|p| p.to_path_buf()) {
            if parent != self.current_path {
                self.navigate_to(parent.clone());
                return Some(parent);
            }
        }
        None
    }

    pub fn go_back_steps(&mut self, steps: usize) -> Option<PathBuf> {
        if steps == 0 || steps > self.history_back.len() {
            return None;
        }
        let mut last = None;
        for _ in 0..steps {
            last = self.go_back();
        }
        last
    }

    pub fn go_forward_steps(&mut self, steps: usize) -> Option<PathBuf> {
        if steps == 0 || steps > self.history_forward.len() {
            return None;
        }
        let mut last = None;
        for _ in 0..steps {
            last = self.go_forward();
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_steps_and_sort_conversions_work() {
        assert_eq!(SortBy::from_str("date"), SortBy::DateModified);
        assert_eq!(SortBy::from_str("date_last_opened"), SortBy::DateLastOpened);
        assert_eq!(SortBy::from_str("date_added"), SortBy::DateAdded);
        assert_eq!(SortBy::from_str("date_created"), SortBy::DateCreated);
        assert_eq!(SortBy::from_str("size"), SortBy::Size);
        assert_eq!(SortBy::from_str("kind"), SortBy::Kind);
        assert_eq!(SortBy::from_str("tags"), SortBy::Tags);
        assert_eq!(SortBy::from_str("other"), SortBy::Name);
        for s in [
            SortBy::Name,
            SortBy::Kind,
            SortBy::DateLastOpened,
            SortBy::DateAdded,
            SortBy::DateModified,
            SortBy::DateCreated,
            SortBy::Size,
            SortBy::Tags,
        ] {
            assert_eq!(SortBy::from_str(s.as_str()), s);
        }
        assert_eq!(SortOrder::from_str("desc"), SortOrder::Descending);
        assert_eq!(SortOrder::from_str("asc"), SortOrder::Ascending);

        let mut st = AppState::new(PathBuf::from("/a"));
        st.navigate_to(PathBuf::from("/b"));
        st.navigate_to(PathBuf::from("/c"));
        st.navigate_to(PathBuf::from("/d"));

        assert_eq!(st.go_back_steps(2), Some(PathBuf::from("/b")));
        assert_eq!(st.current_path, PathBuf::from("/b"));
        assert_eq!(
            st.history_forward,
            vec![PathBuf::from("/d"), PathBuf::from("/c")]
        );
        assert_eq!(st.go_forward_steps(2), Some(PathBuf::from("/d")));
        assert_eq!(st.current_path, PathBuf::from("/d"));
    }
}
