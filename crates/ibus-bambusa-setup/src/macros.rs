//! The macro editor window and the macro file format it imports and exports.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use bambusa_config::{format_macro, parse_macro, read_macros, write_macros};
use gettextrs::gettext;
use gtk::gio::{Cancellable, Settings};
use gtk::glib;
use libadwaita as adw;

/// One editable line of the editor.
struct MacroRow {
    row: gtk::ListBoxRow,
    shortcut: gtk::Entry,
    expansion: gtk::Entry,
}

impl MacroRow {
    fn is_empty(&self) -> bool {
        self.shortcut.text().is_empty() && self.expansion.text().is_empty()
    }

    /// The macro this row holds, trimmed, if both cells are filled in.
    fn pair(&self) -> Option<(String, String)> {
        let shortcut = self.shortcut.text().trim().to_string();
        let expansion = self.expansion.text().trim().to_string();
        (!shortcut.is_empty() && !expansion.is_empty()).then_some((shortcut, expansion))
    }
}

/// The editable list of macros. The last row is always an empty one to type a
/// new macro into.
struct MacroEditor {
    list: gtk::ListBox,
    remove_button: gtk::Button,
    rows: RefCell<Vec<MacroRow>>,
}

impl MacroEditor {
    fn new(macros: &[(String, String)]) -> Rc<Self> {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["boxed-list"])
            .build();
        let remove_button = gtk::Button::from_icon_name("list-remove-symbolic");
        remove_button.set_tooltip_text(Some(&gettext("Remove")));
        let editor = Rc::new(Self {
            list,
            remove_button,
            rows: RefCell::new(Vec::new()),
        });
        for (shortcut, expansion) in macros {
            editor.add_row(shortcut, expansion);
        }
        editor.sync();
        editor
    }

    /// A signal handler that runs `f` on the editor for as long as it is
    /// alive, without the widget keeping the editor alive.
    fn handler<A>(self: &Rc<Self>, f: impl Fn(&Rc<Self>) + 'static) -> impl Fn(&A) + 'static {
        let editor = Rc::downgrade(self);
        move |_| {
            if let Some(editor) = editor.upgrade() {
                f(&editor);
            }
        }
    }

    fn add_row(self: &Rc<Self>, shortcut: &str, expansion: &str) {
        let entry = |text: &str, placeholder: String| {
            gtk::Entry::builder()
                .text(text)
                .placeholder_text(placeholder)
                .has_frame(false)
                .hexpand(true)
                .build()
        };
        let shortcut = entry(shortcut, gettext("Shortcut"));
        let expansion = entry(expansion, gettext("Expansion"));
        let arrow = gtk::Image::from_icon_name("go-next-symbolic");
        arrow.add_css_class("dim-label");

        let cells = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(12)
            .margin_end(12)
            .build();
        cells.append(&shortcut);
        cells.append(&arrow);
        cells.append(&expansion);
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&cells));

        for entry in [&shortcut, &expansion] {
            // Typing into the last row spawns a fresh empty one after it.
            entry.connect_changed(self.handler(Self::sync));
            // Focusing a cell selects its row, so the remove button targets it.
            let focus = gtk::EventControllerFocus::new();
            let (list, row) = (self.list.clone(), row.clone());
            focus.connect_enter(move |_| list.select_row(Some(&row)));
            entry.add_controller(focus);
        }
        self.list.append(&row);
        self.rows.borrow_mut().push(MacroRow {
            row,
            shortcut,
            expansion,
        });
    }

    fn last_row_is_empty(&self) -> bool {
        self.rows.borrow().last().is_some_and(MacroRow::is_empty)
    }

    /// Restore the invariants after any change: one empty row at the end, and
    /// the remove button enabled only when there is something to remove.
    fn sync(self: &Rc<Self>) {
        if !self.last_row_is_empty() {
            self.add_row("", "");
        }
        self.remove_button
            .set_sensitive(self.rows.borrow().len() > 1);
    }

    /// Append an empty row and put the cursor in it.
    fn add_empty_row(self: &Rc<Self>) {
        self.add_row("", "");
        // Take the widgets out first: focusing runs handlers of its own.
        let last = self
            .rows
            .borrow()
            .last()
            .map(|last| (last.row.clone(), last.shortcut.clone()));
        if let Some((row, shortcut)) = last {
            self.list.select_row(Some(&row));
            shortcut.grab_focus();
        }
        self.sync();
    }

    fn remove_selected_row(self: &Rc<Self>) {
        let Some(selected) = self.list.selected_row() else {
            return;
        };
        let position = self.rows.borrow().iter().position(|r| r.row == selected);
        let Some(position) = position else {
            return;
        };
        // The trailing empty row is where new macros are typed; it stays.
        let is_trailing_empty =
            position + 1 == self.rows.borrow().len() && self.last_row_is_empty();
        if is_trailing_empty {
            return;
        }
        let removed = self.rows.borrow_mut().remove(position);
        self.list.remove(&removed.row);
        self.sync();
    }

    /// Add `macros` after the existing ones.
    fn append(self: &Rc<Self>, macros: &[(String, String)]) {
        let trailing_empty = if self.last_row_is_empty() {
            self.rows.borrow_mut().pop()
        } else {
            None
        };
        if let Some(empty) = trailing_empty {
            self.list.remove(&empty.row);
        }
        for (shortcut, expansion) in macros {
            self.add_row(shortcut, expansion);
        }
        self.sync();
    }

    /// The complete macros: rows with both a shortcut and an expansion,
    /// trimmed. Half-filled rows are left out.
    fn macros(&self) -> Vec<(String, String)> {
        self.rows
            .borrow()
            .iter()
            .filter_map(MacroRow::pair)
            .collect()
    }
}

/// Open the macro editor: a two-column (Shortcut / Expansion) list of editable
/// rows over an Add / Remove / Import / Export button row. Changes are saved
/// back to GSettings when the window closes.
pub fn open_editor(settings: &Settings, parent: Option<&gtk::Window>) {
    let window = adw::Window::builder()
        .title(gettext("Edit macros"))
        .modal(true)
        .default_width(520)
        .default_height(440)
        .build();
    if let Some(parent) = parent {
        window.set_transient_for(Some(parent));
    }

    let editor = MacroEditor::new(&read_macros(settings));

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(&column_headers());
    content.append(
        &gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&editor.list)
            .build(),
    );
    content.append(&action_bar(&editor, &window));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&content));
    window.set_content(Some(&toolbar));

    // This handler owns the editor, so it lives exactly as long as the window.
    window.connect_close_request({
        let settings = settings.clone();
        move |_| {
            if let Err(err) = write_macros(&settings, &editor.macros()) {
                eprintln!("ibus-setup-bambusa: could not save the macros: {err}");
            }
            glib::Propagation::Proceed
        }
    });
    window.present();
}

/// Column titles, roughly aligned with the cells below them.
fn column_headers() -> gtk::Box {
    let title = |text: String| {
        gtk::Label::builder()
            .label(text)
            .halign(gtk::Align::Start)
            .hexpand(true)
            .css_classes(["dim-label", "caption"])
            .build()
    };
    let headers = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    headers.append(&title(gettext("Shortcut")));
    // Stands in for the arrow between the two cells.
    headers.append(&gtk::Box::builder().width_request(16).build());
    headers.append(&title(gettext("Expansion")));
    headers
}

/// The bottom bar: add/remove on the left, import/export on the right.
fn action_bar(editor: &Rc<MacroEditor>, window: &adw::Window) -> gtk::Box {
    let add_button = gtk::Button::from_icon_name("list-add-symbolic");
    add_button.set_tooltip_text(Some(&gettext("Add")));
    add_button.connect_clicked(editor.handler(MacroEditor::add_empty_row));
    editor
        .remove_button
        .connect_clicked(editor.handler(MacroEditor::remove_selected_row));
    let add_remove = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .css_classes(["linked"])
        .build();
    add_remove.append(&add_button);
    add_remove.append(&editor.remove_button);

    let import_button = gtk::Button::with_label(&gettext("Import macros"));
    import_button.connect_clicked(editor.handler({
        let window = window.clone();
        move |editor| import(editor, &window)
    }));
    let export_button = gtk::Button::with_label(&gettext("Export macros"));
    export_button.connect_clicked(editor.handler({
        let window = window.clone();
        move |editor| export(editor, &window)
    }));

    let bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .build();
    bar.append(&add_remove);
    bar.append(&gtk::Box::builder().hexpand(true).build());
    bar.append(&import_button);
    bar.append(&export_button);
    bar
}

/// Ask for a macro file and add its macros to the editor.
fn import(editor: &Rc<MacroEditor>, window: &adw::Window) {
    let dialog = gtk::FileDialog::builder()
        .title(gettext("Import macros"))
        .build();
    let (editor, parent) = (Rc::downgrade(editor), window.clone());
    dialog.open(Some(window), Cancellable::NONE, move |picked| {
        // Err means the user cancelled the picker: nothing to do.
        let (Ok(file), Some(editor)) = (picked, editor.upgrade()) else {
            return;
        };
        let content = file
            .path()
            .and_then(|path| std::fs::read_to_string(path).ok());
        let Some(content) = content else {
            let message = gettext("Could not read the file.");
            show_error(&parent, &gettext("Import failed"), &message);
            return;
        };
        match parse_macro_file(&content) {
            Ok(macros) => editor.append(&macros),
            Err(message) => show_error(&parent, &gettext("Import failed"), &message),
        }
    });
}

/// Ask where to save and write the editor's macros there.
fn export(editor: &Rc<MacroEditor>, window: &adw::Window) {
    let dialog = gtk::FileDialog::builder()
        .title(gettext("Export macros"))
        .initial_name("macro.text")
        .build();
    let (editor, parent) = (Rc::downgrade(editor), window.clone());
    dialog.save(Some(window), Cancellable::NONE, move |picked| {
        // Err means the user cancelled the picker: nothing to do.
        let (Ok(file), Some(editor)) = (picked, editor.upgrade()) else {
            return;
        };
        let written = file
            .path()
            .is_some_and(|path| std::fs::write(path, macro_file(&editor.macros())).is_ok());
        if !written {
            let message = gettext("Could not write the file.");
            show_error(&parent, &gettext("Export failed"), &message);
        }
    });
}

/// The macro file for `macros`: one `shortcut:expansion` per line, the format
/// [`parse_macro_file`] reads back.
fn macro_file(macros: &[(String, String)]) -> String {
    macros
        .iter()
        .map(|(shortcut, expansion)| format_macro(shortcut, expansion) + "\n")
        .collect()
}

/// Validate and parse a macro file into `(shortcut, expansion)` pairs. Blank
/// lines and `#`/`;` comments are ignored; every other line must be a
/// `shortcut:expansion` pair with both parts non-empty. Returns a
/// human-readable error for the first malformed line, or if no macros are found.
fn parse_macro_file(content: &str) -> Result<Vec<(String, String)>, String> {
    let mut macros = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some(pair) = parse_macro(line) else {
            return Err(format!(
                "{}\n\n{} {}: {line}",
                gettext(
                    "This file is not a valid macro list — each line must be in the “shortcut:expansion” format."
                ),
                gettext("Line"),
                index + 1,
            ));
        };
        macros.push(pair);
    }
    if macros.is_empty() {
        return Err(gettext("The file does not contain any macros."));
    }
    Ok(macros)
}

/// Show a modal error dialog.
fn show_error(parent: &impl IsA<gtk::Window>, heading: &str, message: &str) {
    let dialog = adw::MessageDialog::new(Some(parent), Some(heading), Some(message));
    dialog.add_response("ok", &gettext("OK"));
    dialog.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(shortcut: &str, expansion: &str) -> (String, String) {
        (shortcut.to_string(), expansion.to_string())
    }

    /// Drives the editor's widgets directly, so it needs a display:
    /// `xvfb-run cargo test -p ibus-bambusa-setup -- --ignored`.
    #[test]
    #[ignore = "needs a display"]
    fn editor_keeps_its_rows_in_step_with_the_widgets() {
        adw::init().expect("a display");
        let editor = MacroEditor::new(&[pair("vn", "Việt Nam")]);
        let row_count = || editor.rows.borrow().len();
        let cell = |row: usize, expansion: bool| {
            let rows = editor.rows.borrow();
            if expansion {
                rows[row].expansion.clone()
            } else {
                rows[row].shortcut.clone()
            }
        };
        // One macro plus the empty row to type the next one into.
        assert_eq!(row_count(), 2);
        assert!(editor.remove_button.is_sensitive());

        // Typing into the empty row spawns a new one; a half-filled row is
        // not a macro yet.
        cell(1, false).set_text("ko");
        assert_eq!(row_count(), 3);
        assert_eq!(editor.macros(), [pair("vn", "Việt Nam")]);
        cell(1, true).set_text(" không ");
        assert_eq!(
            editor.macros(),
            [pair("vn", "Việt Nam"), pair("ko", "không")]
        );

        // Remove the selected row; the trailing empty row cannot be removed.
        let first = editor.rows.borrow()[0].row.clone();
        editor.list.select_row(Some(&first));
        editor.remove_selected_row();
        assert_eq!(editor.macros(), [pair("ko", "không")]);
        let last = editor.rows.borrow()[1].row.clone();
        editor.list.select_row(Some(&last));
        editor.remove_selected_row();
        assert_eq!(row_count(), 2);

        // Imported macros land after the existing ones, before a fresh empty row.
        editor.append(&[pair("tp", "thành phố")]);
        assert_eq!(
            editor.macros(),
            [pair("ko", "không"), pair("tp", "thành phố")]
        );
        assert_eq!(row_count(), 3);
        editor.add_empty_row();
        assert_eq!(row_count(), 4);

        // Clearing everything leaves just the empty row, with nothing to remove.
        for _ in 0..3 {
            let first = editor.rows.borrow()[0].row.clone();
            editor.list.select_row(Some(&first));
            editor.remove_selected_row();
        }
        assert_eq!(row_count(), 1);
        assert!(!editor.remove_button.is_sensitive());
        assert!(editor.macros().is_empty());
    }

    #[test]
    fn parses_a_valid_file() {
        let content = "# a comment\n; another\n\nvn:Việt Nam\nbtw:  by the way \n";
        let pairs = parse_macro_file(content).unwrap();
        assert_eq!(
            pairs,
            vec![
                ("vn".to_string(), "Việt Nam".to_string()),
                ("btw".to_string(), "by the way".to_string()),
            ]
        );
    }

    #[test]
    fn rejects_a_line_without_a_colon() {
        assert!(parse_macro_file("vn:ok\nnot a macro line\n").is_err());
    }

    #[test]
    fn rejects_empty_shortcut_or_expansion() {
        assert!(parse_macro_file(":value").is_err());
        assert!(parse_macro_file("key:").is_err());
    }

    #[test]
    fn exported_file_imports_back() {
        let pairs = vec![
            ("vn".to_string(), "Việt Nam".to_string()),
            ("url".to_string(), "https://example.org".to_string()),
        ];
        assert_eq!(parse_macro_file(&macro_file(&pairs)), Ok(pairs));
    }

    #[test]
    fn rejects_a_file_with_no_macros() {
        assert!(parse_macro_file("# only comments\n\n").is_err());
    }
}
