//! Every user action, and the pull-down menu that lists them.

use rc_domain::{SortMode, ViewMode};

pub const LEFT: usize = 0;
pub const RIGHT: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Help,
    UserMenu,
    View,
    Edit,
    NewFile,
    Copy,
    Move,
    MkDir,
    Delete,
    Menu,
    Quit,
    Drive(usize),
    Find,
    History,
    Tree,
    Pack,
    Unpack,
    Split,
    Merge,
    Attributes,
    SelectGroup,
    UnselectGroup,
    Invert,
    Swap,
    UserScreen,
    ToggleInactive,
    TogglePanel(usize),
    Compare,
    DirSizes,
    EditMenu,
    EditExtensions,
    Filter(usize),
    SetView(usize, ViewMode),
    SetSort(usize, SortMode),
    Reread,
    ToggleHidden,
    ToggleKeyBar,
    ToggleMiniStatus,
    ToggleClock,
    ToggleConfirmDelete,
    ToggleConfirmOverwrite,
    ToggleConfirmExit,
    SaveSetup,
    Sync,
    FormatDisk,
    CopyDisk,
    LabelDisk,
    Link,
    Cleanup,
    SystemInfo,
    Terminal,
    Print,
    Mail,
    ExternalView,
    ExternalEdit,
    Colours,
    ToggleAutoMenus,
    TogglePathPrompt,
    ToggleHalfHeight,
    SetViewerProgram,
    SetEditorProgram,
    EditColours,
    Lines,
}

pub const MENU_TITLES: [&str; 6] = ["Left", "Files", "Disk", "Commands", "Options", "Right"];

/// `None` is a separator line.
pub type MenuEntry = Option<(&'static str, &'static str, Command)>;

fn panel_menu(side: usize) -> Vec<MenuEntry> {
    use Command::*;
    let drive = if side == LEFT { "Alt+F1" } else { "Alt+F2" };
    let toggle = if side == LEFT { "Ctrl+F1" } else { "Ctrl+F2" };
    vec![
        Some(("Brief", "", SetView(side, ViewMode::Brief))),
        Some(("Full", "", SetView(side, ViewMode::Full))),
        Some(("Info", "Ctrl+L", SetView(side, ViewMode::Info))),
        Some(("Tree", "", SetView(side, ViewMode::Tree))),
        Some(("Quick view", "Ctrl+Q", SetView(side, ViewMode::QuickView))),
        Some(("On/Off", toggle, TogglePanel(side))),
        None,
        Some(("Sort by name", "Ctrl+F3", SetSort(side, SortMode::Name))),
        Some(("Sort by extension", "Ctrl+F4", SetSort(side, SortMode::Extension))),
        Some(("Sort by time", "Ctrl+F5", SetSort(side, SortMode::Time))),
        Some(("Sort by size", "Ctrl+F6", SetSort(side, SortMode::Size))),
        Some(("Unsorted", "Ctrl+F7", SetSort(side, SortMode::Unsorted))),
        None,
        Some(("Re-read", "Ctrl+R", Reread)),
        Some(("Filter...", "", Filter(side))),
        Some(("Drive...", drive, Drive(side))),
    ]
}

pub fn menu(index: usize) -> Vec<MenuEntry> {
    use Command::*;
    match index {
        0 => panel_menu(LEFT),
        1 => vec![
            Some(("Help", "F1", Help)),
            Some(("User menu", "F2", UserMenu)),
            Some(("View", "F3", View)),
            Some(("Edit", "F4", Edit)),
            Some(("External view", "Alt+F3", ExternalView)),
            Some(("External edit", "Alt+F4", ExternalEdit)),
            Some(("Print", "", Print)),
            Some(("Send by mail", "", Mail)),
            Some(("New file...", "Shift+F4", NewFile)),
            Some(("Copy", "F5", Copy)),
            Some(("Rename or move", "F6", Move)),
            Some(("Make directory", "F7", MkDir)),
            Some(("Delete", "F8", Delete)),
            Some(("File attributes", "Ctrl+A", Attributes)),
            None,
            Some(("Select group", "Gray +", SelectGroup)),
            Some(("Unselect group", "Gray -", UnselectGroup)),
            Some(("Invert selection", "Gray *", Invert)),
            None,
            Some(("Pack files", "Alt+F5", Pack)),
            Some(("Unpack archive", "Alt+F6", Unpack)),
            Some(("Split file...", "", Split)),
            Some(("Merge files", "", Merge)),
            None,
            Some(("Quit", "F10", Quit)),
        ],
        2 => vec![
            Some(("Synchronise directories", "", Sync)),
            Some(("Format diskette...", "", FormatDisk)),
            Some(("Copy diskette...", "", CopyDisk)),
            Some(("Label disk...", "", LabelDisk)),
            Some(("Commander Link...", "", Link)),
            Some(("Disk cleanup", "", Cleanup)),
        ],
        3 => vec![
            Some(("Directory tree", "Alt+F10", Tree)),
            Some(("Find file", "Alt+F7", Find)),
            Some(("History", "Alt+F8", History)),
            None,
            Some(("Swap panels", "Ctrl+U", Swap)),
            Some(("Show user screen", "Ctrl+O", UserScreen)),
            Some(("Inactive panel On/Off", "Ctrl+P", ToggleInactive)),
            Some(("Compare directories", "", Compare)),
            Some(("Directory sizes", "Ctrl+S", DirSizes)),
            None,
            Some(("Edit user menu", "", EditMenu)),
            Some(("Edit extension file", "", EditExtensions)),
            None,
            Some(("System information", "", SystemInfo)),
            Some(("Terminal...", "", Terminal)),
        ],
        4 => vec![
            Some(("Confirm delete", "", ToggleConfirmDelete)),
            Some(("Confirm overwrite", "", ToggleConfirmOverwrite)),
            Some(("Confirm exit", "", ToggleConfirmExit)),
            None,
            Some(("Show hidden files", "Ctrl+H", ToggleHidden)),
            Some(("Key bar", "Ctrl+B", ToggleKeyBar)),
            Some(("Mini status", "", ToggleMiniStatus)),
            Some(("Clock", "", ToggleClock)),
            Some(("Path prompt", "", TogglePathPrompt)),
            Some(("Half-height panels", "", ToggleHalfHeight)),
            Some(("Auto menus", "", ToggleAutoMenus)),
            None,
            Some(("Colours...", "", Colours)),
            Some(("Edit colours...", "", EditColours)),
            Some(("25/50 lines", "Alt+F9", Lines)),
            Some(("External viewer...", "", SetViewerProgram)),
            Some(("External editor...", "", SetEditorProgram)),
            None,
            Some(("Save setup", "Shift+F9", SaveSetup)),
        ],
        _ => panel_menu(RIGHT),
    }
}

pub const HELP: &str = "\
F1 Help        F2 User menu   F3 View        F4 Edit       F5 Copy
F6 Ren/Move    F7 Make dir    F8 Delete      F9 Menus      F10 Quit
(no F-keys? press Esc then 1..9, 0)

Tab            switch panel          Enter        open dir / archive / file
Ins, Ctrl+T    select file           + - *        select, unselect, invert
Alt+letters    quick search          Ctrl+PgUp    parent directory
Ctrl+\\         root directory        Shift+F4     new file
Alt+F1/F2      drive left/right      Alt+F5/F6    pack / unpack
Alt+F3/F4      external view/edit    F9 Disk      sync, link, disks
Alt+F9         25/50 lines           F9 Options   colours, settings
Alt+F7         find file             Alt+F8       command history
Alt+F10        directory tree        Ctrl+A       file attributes
Ctrl+F1/F2     panel on/off          Ctrl+F3..F7  sort mode
Ctrl+L         info panel            Ctrl+Q       quick view
Ctrl+U         swap panels           Ctrl+O       user screen
Ctrl+P         inactive panel        Ctrl+R       re-read
Ctrl+H         hidden files          Ctrl+B       key bar
Ctrl+S         directory sizes       Shift+F9     save setup
Ctrl+J         file name to command line          Ctrl+E/X  history

Mouse: click selects, double click opens, right click marks.

Viewer:  F2 wrap  F4 hex  F7 search  F8 raw/formatted  F9 print  Esc close
Editor:  F2 save  F3 mark block  F5 copy  F6 move  F8 delete block
         F4 replace  F7 search  Shift+F7 next  Ctrl+Y del line
         Ctrl+Z undo  Ins overwrite  Esc close";
