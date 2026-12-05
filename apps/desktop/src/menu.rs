//! Native macOS application menu bar configuration for HEX Desktop.
//!
//! Provides the standard macOS menu structure matching Apple HIG and Hermes Desktop:
//! - App Menu: About, Check for Updates..., Preferences (⌘,), Hide (⌘H), Quit (⌘Q)
//! - File Menu: New Window (⇧⌘N), New Chat (⌘N), Close Window (⇧⌘W) (`⌘W` closes active tab)
//! - Edit Menu: Undo (⌘Z), Redo (⇧⌘Z), Cut (⌘X), Copy (⌘C), Paste (⌘V), Select All (⌘A)
//! - View Menu: Quick Ask, Background Processes, Toggle Sidebar (⌘B), Command Palette (⌘K)
//! - Help Menu: Keyboard Shortcuts (⌘/), Reveal Logs, Check for Updates..., About HEX Desktop

use gpui::*;

use crate::shortcuts::{
    About, CheckForUpdates, CloseWindow, Copy, Cut, Hide, NewChat, NewWindow, OpenDocumentation,
    OpenProcesses, OpenSettings, Paste, QuickAsk, Quit, Redo, ReportIssue, RevealLogs, SelectAll,
    ShowShortcuts, ToggleCommandPalette, ToggleRightSidebar, ToggleSidebar, Undo,
};

/// Constructs the full macOS application menu hierarchy.
pub fn application_menus() -> Vec<Menu> {
    vec![
        Menu {
            name: "HEX Desktop".into(),
            items: vec![
                MenuItem::action("About HEX Desktop", About),
                MenuItem::action("Check for Updates...", CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action("Preferences...", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Hide HEX", Hide),
                MenuItem::action("Quit HEX", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New Window", NewWindow),
                MenuItem::action("New Chat", NewChat),
                MenuItem::separator(),
                MenuItem::action("Close Window", CloseWindow),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Undo", Undo),
                MenuItem::action("Redo", Redo),
                MenuItem::separator(),
                MenuItem::action("Cut", Cut),
                MenuItem::action("Copy", Copy),
                MenuItem::action("Paste", Paste),
                MenuItem::action("Select All", SelectAll),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Quick Ask...", QuickAsk),
                MenuItem::action("Background Processes...", OpenProcesses),
                MenuItem::separator(),
                MenuItem::action("Toggle Sidebar", ToggleSidebar),
                MenuItem::action("Toggle Right Sidebar", ToggleRightSidebar),
                MenuItem::action("Command Palette...", ToggleCommandPalette),
            ],
        },
        Menu {
            name: "Help".into(),
            items: vec![
                MenuItem::action("Keyboard Shortcuts", ShowShortcuts),
                MenuItem::action("Documentation", OpenDocumentation),
                MenuItem::action("Report an Issue...", ReportIssue),
                MenuItem::action("Reveal Logs", RevealLogs),
                MenuItem::separator(),
                MenuItem::action("Check for Updates...", CheckForUpdates),
                MenuItem::action("About HEX Desktop", About),
            ],
        },
    ]
}

/// Configure and attach application menus on the GPUI platform.
pub fn init_menus(cx: &App) {
    cx.set_menus(application_menus());
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_application_menus_structure() {
        let menus = application_menus();
        assert_eq!(menus.len(), 5);

        assert_eq!(menus[0].name.as_ref(), "HEX Desktop");
        assert_eq!(menus[1].name.as_ref(), "File");
        assert_eq!(menus[2].name.as_ref(), "Edit");
        assert_eq!(menus[3].name.as_ref(), "View");
        assert_eq!(menus[4].name.as_ref(), "Help");

        // View menu pairs Quick Ask and process supervision with the sidebar
        // and palette navigation.
        let view_items = &menus[3].items;
        assert_eq!(view_items.len(), 6);
        assert_eq!(
            view_items
                .iter()
                .filter(|item| matches!(item, MenuItem::Separator))
                .count(),
            1
        );
    }
}
