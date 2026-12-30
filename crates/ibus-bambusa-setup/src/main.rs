//! Preferences GUI for ibus-bambusa.
//!
//! A small libadwaita window bound directly to the GSettings (dconf) schema the
//! engine reads. Switches use `Settings::bind`, so toggling a row writes the
//! key immediately; the engine picks it up on the next focus.

mod macros;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use bambusa_config::{InputMode, SCHEMA_ID, keys};
use bambusa_core::charset_names;
use gettextrs::{
    LocaleCategory, bind_textdomain_codeset, bindtextdomain, gettext, setlocale, textdomain,
};
use gtk::StringList;
use gtk::gio::prelude::*;
use gtk::gio::{ApplicationFlags, Settings};
use gtk::glib::ExitCode;
use libadwaita as adw;

const APP_ID: &str = "org.freedesktop.IBus.bambusa.setup";
const GETTEXT_DOMAIN: &str = "ibus-bambusa";
/// Where the build installs message catalogues (Meson passes its `localedir`).
const LOCALEDIR: &str = match option_env!("BAMBUSA_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/share/locale",
};

fn init_i18n() {
    // SAFETY: called first thing in `main`, before GTK or anything else has
    // spawned a thread, so nothing can read the locale concurrently.
    unsafe {
        setlocale(LocaleCategory::LcAll, "");
    }
    let _ = bindtextdomain(GETTEXT_DOMAIN, LOCALEDIR);
    let _ = bind_textdomain_codeset(GETTEXT_DOMAIN, "UTF-8");
    let _ = textdomain(GETTEXT_DOMAIN);
}

fn main() {
    init_i18n();
    // IBus and GNOME launch the setup with an extra argv[1] (the basename, per
    // ibus-setup's convention); HANDLES_COMMAND_LINE lets us accept and ignore
    // any arguments instead of bailing out as the default flags would.
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_command_line(|app, _cmdline| {
        app.activate();
        ExitCode::SUCCESS
    });
    app.connect_activate(|app| {
        // Single-instance: launching again (clicking Preferences repeatedly)
        // re-activates the running process, so just raise the existing window
        // instead of opening another.
        if let Some(window) = app.active_window() {
            window.present();
        } else {
            build_ui(app);
        }
    });
    app.run();
}

fn build_ui(app: &adw::Application) {
    install_keycap_css();
    let settings = Settings::new(SCHEMA_ID);
    let page = adw::PreferencesPage::new();

    // Output charset. The internal names are the encoder keys / stored values;
    // the list shows translatable display labels for them.
    let output = group("Output");
    let charsets = charset_names();
    let labels: Vec<String> = charsets.iter().map(|c| charset_label(c)).collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let charset_row = adw::ComboRow::builder()
        .title(gettext("Character set"))
        .model(&StringList::new(&label_refs))
        .build();
    let current: String = settings.string(keys::OUTPUT_CHARSET).into();
    if let Some(idx) = charsets.iter().position(|c| *c == current.as_str()) {
        charset_row.set_selected(idx as u32);
    }
    {
        let settings = settings.clone();
        charset_row.connect_selected_notify(move |row| {
            if let Some(name) = charset_names().get(row.selected() as usize) {
                let _ = settings.set_string(keys::OUTPUT_CHARSET, name);
            }
        });
    }
    output.add(&charset_row);
    page.add(&output);

    // Input mode: one entry per mode the engine supports.
    let input = group("Input");
    let mode_labels = InputMode::ALL.map(|mode| match mode {
        InputMode::Preedit => gettext("Preedit"),
        InputMode::SurroundingText => gettext("Surrounding text"),
    });
    let mode_row = adw::ComboRow::builder()
        .title(gettext("Input mode"))
        .model(&StringList::new(
            &mode_labels.each_ref().map(String::as_str),
        ))
        .build();
    let current = InputMode::from_stored(settings.enum_(keys::INPUT_MODE));
    let selected = InputMode::ALL.iter().position(|&mode| mode == current);
    mode_row.set_selected(selected.unwrap_or(0) as u32);
    {
        let settings = settings.clone();
        mode_row.connect_selected_notify(move |row| {
            if let Some(mode) = InputMode::ALL.get(row.selected() as usize) {
                let _ = settings.set_enum(keys::INPUT_MODE, mode.to_stored());
            }
        });
    }
    input.add(&mode_row);
    page.add(&input);

    // Tone marking.
    let tones = group("Tone marking");
    add_switch(
        &tones,
        &settings,
        "Free tone marking",
        "Accept tone marks anywhere in the word, not only after the vowel.",
        keys::FREE_TONE_MARKING,
    );
    add_switch(
        &tones,
        &settings,
        "Modern tone placement",
        "Place the tone on the second vowel in cases like “oa”, “uy” (hoà, not hòa).",
        keys::MODERN_TONE_STYLE,
    );
    page.add(&tones);

    // Spell checking.
    let spell = group("Spell checking");
    add_switch(
        &spell,
        &settings,
        "Check spelling",
        "Fall back to the raw keystrokes when a word is not valid Vietnamese.",
        keys::SPELL_CHECK,
    );
    add_switch(
        &spell,
        &settings,
        "Use spelling rules",
        "Accept syllables that follow Vietnamese spelling rules.",
        keys::SPELL_CHECK_RULES,
    );
    add_switch(
        &spell,
        &settings,
        "Use dictionary",
        "Also accept whole words found in the bundled dictionary.",
        keys::SPELL_CHECK_DICTS,
    );
    page.add(&spell);

    // Behaviour.
    let behaviour = group("Behaviour");
    add_switch(
        &behaviour,
        &settings,
        "Restore non-Vietnamese words",
        "Undo composition automatically for words that are not Vietnamese.",
        keys::AUTO_RESTORE_NON_VN,
    );
    add_switch(
        &behaviour,
        &settings,
        "Hide preedit underline",
        "",
        keys::HIDE_UNDERLINE,
    );
    page.add(&behaviour);

    // Macros.
    page.add(&build_macros_group(&settings));

    let header = adw::HeaderBar::new();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&page));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(gettext("Bambusa Preferences"))
        .default_width(460)
        .default_height(640)
        .content(&toolbar)
        .build();

    // Primary menu (hamburger) next to the window controls.
    let menu = gtk::gio::Menu::new();
    menu.append(Some(&gettext("Help")), Some("win.help"));
    menu.append(Some(&gettext("About")), Some("win.about"));
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text(gettext("Main menu"))
        .menu_model(&menu)
        .build();
    header.pack_end(&menu_button);

    let about = gtk::gio::SimpleAction::new("about", None);
    about.connect_activate({
        let window = window.clone();
        move |_, _| show_about(&window)
    });
    window.add_action(&about);

    let help = gtk::gio::SimpleAction::new("help", None);
    help.connect_activate({
        let window = window.clone();
        move |_, _| open_help(&window)
    });
    window.add_action(&help);

    window.present();
}

/// Show the standard libadwaita About window.
fn show_about(parent: &impl IsA<gtk::Window>) {
    let about = adw::AboutWindow::builder()
        .transient_for(parent)
        .modal(true)
        .application_name("Bambusa")
        .application_icon("input-keyboard")
        .version(env!("CARGO_PKG_VERSION"))
        // The main-page subtitle: use the description rather than a name.
        .developer_name(gettext("A Vietnamese input method for GNOME."))
        .copyright("© 2025–2026 Trung Lê")
        .license_type(gtk::License::Gpl30)
        .comments(gettext("A Vietnamese input method for GNOME."))
        .website("https://github.com/runlevel5/ibus-bambusa")
        .issue_url("https://github.com/runlevel5/ibus-bambusa/issues")
        .build();

    // Credits page (shown above Legal).
    about.add_credit_section(Some(&gettext("Coded by")), &["Lê Đức Trung"]);
    about.add_credit_section(
        Some(&gettext("Based on ibus-bamboo by")),
        &["Lương Thanh Lâm <ltlam93@gmail.com>"],
    );
    about.add_credit_section(
        Some(&gettext("Dictionary by")),
        &[
            "Hồ Ngọc Đức",
            "Ngô Quốc Hưng",
            "Free Vietnamese Dictionary Project",
            "Vietnamese Wiktionary",
        ],
    );

    about.present();
}

/// Per-method typing reference: `(method, [(effect, space-separated keys)])`.
/// Effects are translatable (the Vietnamese tone names are the `vi` strings);
/// letters and method names are shown verbatim.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Telex",
        &[
            ("Acute tone (e.g. á)", "Vowel + S"),
            ("Grave tone (e.g. à)", "Vowel + F"),
            ("Hook above tone (e.g. ả)", "Vowel + R"),
            ("Tilde tone (e.g. ã)", "Vowel + X"),
            ("Dot below tone (e.g. ạ)", "Vowel + J"),
            ("Remove tone", "Vowel + Z"),
            ("â", "A + A"),
            ("ê", "E + E"),
            ("ô", "O + O"),
            ("ă", "A + W"),
            ("ơ", "O + W"),
            ("ư", "U + W"),
            ("đ", "D + D"),
        ],
    ),
    (
        "VNI",
        &[
            ("Acute tone (e.g. á)", "Vowel + 1"),
            ("Grave tone (e.g. à)", "Vowel + 2"),
            ("Hook above tone (e.g. ả)", "Vowel + 3"),
            ("Tilde tone (e.g. ã)", "Vowel + 4"),
            ("Dot below tone (e.g. ạ)", "Vowel + 5"),
            ("Circumflex (e.g. â ê ô)", "Vowel + 6"),
            ("Horn (e.g. ơ ư)", "Vowel + 7"),
            ("Breve (e.g. ă)", "Vowel + 8"),
            ("đ", "D + 9"),
            ("Remove tone", "Vowel + 0"),
        ],
    ),
    (
        "VIQR",
        &[
            ("Acute tone (e.g. á)", "Vowel + '"),
            ("Grave tone (e.g. à)", "Vowel + `"),
            ("Hook above tone (e.g. ả)", "Vowel + ?"),
            ("Tilde tone (e.g. ã)", "Vowel + ~"),
            ("Dot below tone (e.g. ạ)", "Vowel + ."),
            ("Circumflex (e.g. â ê ô)", "Vowel + ^"),
            ("Horn (e.g. ơ ư)", "Vowel + +"),
            ("Breve (e.g. ă)", "Vowel + ("),
            ("đ", "D + D"),
            ("Remove tone", "Vowel + -"),
        ],
    ),
];

/// Show a Help window: one section per input method, each row pairing the effect
/// with the keystrokes (rendered as keycaps).
fn open_help(parent: &impl IsA<gtk::Window>) {
    let window = adw::Window::builder()
        .title(gettext("How to type"))
        .modal(true)
        .transient_for(parent)
        .default_width(460)
        .default_height(620)
        .build();

    // The scrollable list of sections.
    let list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(6)
        .margin_bottom(18)
        .margin_start(12)
        .margin_end(12)
        .build();
    let clamp = adw::Clamp::builder().child(&list).build();
    let scrolled = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build();

    // Tag pills that jump to each section.
    let pills = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .halign(gtk::Align::Center)
        .homogeneous(false)
        .row_spacing(6)
        .column_spacing(6)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(12)
        .margin_end(12)
        .build();

    let mut groups = Vec::new();
    let mut buttons = Vec::new();
    for (method, rows) in HELP {
        let group = adw::PreferencesGroup::builder().title(*method).build();
        for (effect, keys) in *rows {
            let row = adw::ActionRow::builder().title(gettext(*effect)).build();
            row.add_suffix(&keycaps(keys));
            group.add(&row);
        }
        list.append(&group);
        groups.push(group);

        let pill = gtk::Button::builder()
            .label(*method)
            .css_classes(["pill"])
            .build();
        pills.insert(&pill, -1);
        buttons.push(pill);
    }

    // A pill filters to its section; clicking the active pill again shows all.
    let groups = Rc::new(groups);
    let buttons = Rc::new(buttons);
    let active: Rc<RefCell<Option<usize>>> = Rc::new(RefCell::new(None));
    for (i, pill) in buttons.iter().enumerate() {
        pill.connect_clicked({
            let groups = groups.clone();
            let buttons = buttons.clone();
            let active = active.clone();
            move |_| {
                let selected = if *active.borrow() == Some(i) {
                    None
                } else {
                    Some(i)
                };
                *active.borrow_mut() = selected;
                for (j, group) in groups.iter().enumerate() {
                    group.set_visible(selected.is_none() || selected == Some(j));
                }
                for (j, button) in buttons.iter().enumerate() {
                    if selected == Some(j) {
                        button.add_css_class("suggested-action");
                    } else {
                        button.remove_css_class("suggested-action");
                    }
                }
            }
        });
    }

    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.append(&pills);
    outer.append(&scrolled);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&outer));
    window.set_content(Some(&toolbar));
    window.present();
}

/// A row of keycaps for a `" + "`-separated key string (e.g. `"Vowel + S"`),
/// with a dimmed `+` between them. The `Vowel` placeholder is translatable.
fn keycaps(keys: &str) -> gtk::Box {
    let row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();
    for (i, token) in keys.split(" + ").enumerate() {
        if i > 0 {
            let plus = gtk::Label::new(Some("+"));
            plus.add_css_class("dim-label");
            row.append(&plus);
        }
        let text = if token == "Vowel" {
            gettext("Vowel")
        } else {
            token.to_string()
        };
        let label = gtk::Label::builder()
            .label(text)
            .css_classes(["bambusa-key", "monospace"])
            .build();
        row.append(&label);
    }
    row
}

/// Install the keycap style once, on the default display.
fn install_keycap_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(
        ".bambusa-key { \
         border: 1px solid alpha(currentColor, 0.25); \
         border-radius: 6px; \
         padding: 1px 7px; \
         min-width: 12px; \
         }",
    );
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// The "Macros" group: the two toggles plus an "edit" button that opens the
/// macro editor window.
fn build_macros_group(settings: &Settings) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Macros"))
        .build();

    add_switch(
        &group,
        settings,
        "Enable macros",
        "Expand a shortcut to its full text on Space or Tab.",
        keys::MACROS_ENABLED,
    );
    add_switch(
        &group,
        settings,
        "Auto-capitalize macros",
        "Match the expansion's case to how you type the shortcut.",
        keys::AUTO_CAPITALIZE_MACROS,
    );

    let edit = gtk::Button::builder()
        .icon_name("document-edit-symbolic")
        .tooltip_text(gettext("Edit macros"))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    edit.connect_clicked({
        let settings = settings.clone();
        move |button| {
            let parent = button.root().and_downcast::<gtk::Window>();
            macros::open_editor(&settings, parent.as_ref());
        }
    });
    group.set_header_suffix(Some(&edit));

    group
}

/// The display label for a charset internal name (most are shown verbatim; the
/// Vietnamese-named ones get a translatable label).
fn charset_label(name: &str) -> String {
    if name == "Unicode tổ hợp" {
        gettext("Composed Unicode")
    } else {
        name.to_string()
    }
}

fn group(title: &str) -> adw::PreferencesGroup {
    adw::PreferencesGroup::builder()
        .title(gettext(title))
        .build()
}

/// A switch row bound two-way to a boolean GSettings key.
fn add_switch(
    group: &adw::PreferencesGroup,
    settings: &Settings,
    title: &str,
    subtitle: &str,
    key: &str,
) {
    let row = adw::SwitchRow::builder().title(gettext(title)).build();
    if !subtitle.is_empty() {
        row.set_subtitle(&gettext(subtitle));
    }
    settings.bind(key, &row, "active").build();
    group.add(&row);
}
