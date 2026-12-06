mod job;

use gtk::{gdk, gio, glib, prelude::*};
use job::{Event, Kind};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{self, Sender},
    time::Duration,
};
use stm32_flasher::{
    connection::Connection,
    dfu::DeviceInfo,
    image::{parse_address, Image, FLASH_SIZE},
};

struct State {
    devices: Vec<Connection>,
    file: Option<PathBuf>,
    backup_directory: PathBuf,
    last_backup: Option<PathBuf>,
    busy: bool,
    scanning: bool,
}

struct Ui {
    window: gtk::ApplicationWindow,
    state: RefCell<State>,
    sender: Sender<Event>,
    device: gtk::DropDown,
    refresh: gtk::Button,
    inspect: gtk::Button,
    usb_setup: gtk::Button,
    badge: gtk::Label,
    connection: gtk::Label,
    transport_label: gtk::Label,
    file_button: gtk::Button,
    file_name: gtk::Label,
    file_meta: gtk::Label,
    address: gtk::Entry,
    validation: gtk::Label,
    size: gtk::Label,
    sector_count: gtk::Label,
    preserved: gtk::Label,
    sector_map: gtk::Box,
    backup_label: gtk::Label,
    backup_button: gtk::Button,
    open_backup: gtk::Button,
    help: gtk::Button,
    consent: gtk::CheckButton,
    flash: gtk::Button,
    verify: gtk::Button,
    notice: gtk::Box,
    notice_title: gtk::Label,
    notice_body: gtk::Label,
    progress: gtk::ProgressBar,
    progress_label: gtk::Label,
    log: gtk::TextBuffer,
    log_expander: gtk::Expander,
    log_window: gtk::Window,
}

fn label(text: &str, class: &str) -> gtk::Label {
    let result = gtk::Label::new(Some(text));
    result.set_xalign(0.0);
    result.add_css_class(class);
    result
}

fn wrapped(text: &str, class: &str) -> gtk::Label {
    let result = label(text, class);
    result.set_wrap(true);
    result.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    result
}

fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}
fn row(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}
fn button(text: &str, class: &str) -> gtk::Button {
    let result = gtk::Button::with_label(text);
    result.add_css_class(class);
    result.set_cursor_from_name(Some("pointer"));
    result
}

fn section(number: &str, title: &str) -> gtk::Box {
    let heading = row(10);
    if !number.is_empty() {
        heading.append(&label(number, "section-index"));
    }
    heading.append(&label(title, "section-title"));
    heading
}

fn metric(value: &str, title: &str) -> (gtk::Box, gtk::Label) {
    let group = column(4);
    group.set_hexpand(true);
    let value = label(value, "metric-value");
    group.append(&value);
    group.append(&label(title, "metric-label"));
    (group, value)
}

fn chip_picture() -> gtk::DrawingArea {
    let drawing = gtk::DrawingArea::new();
    drawing.set_content_width(164);
    drawing.set_content_height(106);
    drawing.set_draw_func(|_, context, width, height| {
        let x = (width as f64 - 76.0) / 2.0;
        let y = (height as f64 - 76.0) / 2.0;
        context.set_line_width(1.0);
        context.set_source_rgb(0.18, 0.32, 0.34);
        for index in 0..7 {
            let offset = 10.0 + index as f64 * 9.0;
            for (ax, ay, bx, by) in [
                (x - 12.0, y + offset, x, y + offset),
                (x + 76.0, y + offset, x + 88.0, y + offset),
                (x + offset, y - 12.0, x + offset, y),
                (x + offset, y + 76.0, x + offset, y + 88.0),
            ] {
                context.move_to(ax, ay);
                context.line_to(bx, by);
            }
        }
        let _ = context.stroke();
        context.set_source_rgb(0.10, 0.22, 0.25);
        context.rectangle(x, y, 76.0, 76.0);
        let _ = context.fill();
        context.set_source_rgb(0.29, 0.57, 0.54);
        context.rectangle(x + 0.5, y + 0.5, 75.0, 75.0);
        let _ = context.stroke();
        context.set_source_rgb(0.82, 0.91, 0.87);
        context.select_font_face(
            "sans-serif",
            gtk::cairo::FontSlant::Normal,
            gtk::cairo::FontWeight::Bold,
        );
        context.set_font_size(24.0);
        context.move_to(x + 22.0, y + 40.0);
        let _ = context.show_text("F4");
        context.set_source_rgb(0.44, 0.66, 0.62);
        context.set_font_size(8.0);
        context.move_to(x + 13.0, y + 57.0);
        let _ = context.show_text("STM32 · ARM");
        context.arc(x + 8.0, y + 8.0, 2.0, 0.0, std::f64::consts::TAU);
        let _ = context.fill();
    });
    drawing
}

impl Ui {
    fn new(app: &gtk::Application) -> Rc<Self> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("STM32 Flasher")
            .default_width(1100)
            .default_height(890)
            .build();
        window.set_size_request(940, 700);
        window.set_icon_name(Some("io.stm32flasher.Desktop"));
        let root = row(0);
        root.add_css_class("app-root");
        window.set_child(Some(&root));

        let sidebar = column(0);
        sidebar.add_css_class("sidebar");
        let brand = row(9);
        brand.append(&label("▣", "brand-mark"));
        brand.append(&label("STM32", "brand-title"));
        sidebar.append(&brand);
        sidebar.append(&label("HEDEF CİHAZ", "brand-caption"));
        let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
        separator.set_margin_top(26);
        separator.set_margin_bottom(12);
        sidebar.append(&separator);
        sidebar.append(&chip_picture());
        sidebar.append(&label("STM32F407VG", "board-title"));
        sidebar.append(&label("1 MiB dahili flash", "board-subtitle"));
        let specifications = column(21);
        let transport_label = label("ST-Link / USB DFU", "board-subtitle");
        specifications.set_margin_top(32);
        for (title, value) in [
            ("BAĞLANTI", "ST-Link / USB DFU"),
            ("DAHİLİ FLASH", "1 MiB · 12 sektör"),
            ("ADRES ARALIĞI", "0x08000000\n0x080FFFFF"),
            ("DOSYA BİÇİMİ", "Ham binary (.bin)"),
        ] {
            let group = column(7);
            group.append(&label(title, "brand-caption"));
            if title == "BAĞLANTI" {
                group.append(&transport_label);
            } else {
                group.append(&label(value, "board-subtitle"));
            }
            specifications.append(&group);
        }
        sidebar.append(&specifications);
        let spacer = column(0);
        spacer.set_vexpand(true);
        sidebar.append(&spacer);
        let sidebar_footer = column(7);
        sidebar_footer.add_css_class("sidebar-footer");
        sidebar_footer.append(&label(
            concat!("v", env!("CARGO_PKG_VERSION")),
            "brand-caption",
        ));
        let sidebar_note = wrapped("Yükleme sonrası\nBOOT0=0 → RESET", "step-caption");
        sidebar_note.set_max_width_chars(21);
        sidebar_footer.append(&sidebar_note);
        sidebar.append(&sidebar_footer);
        root.append(&sidebar);

        let workspace = column(0);
        workspace.add_css_class("workspace");
        workspace.set_hexpand(true);
        root.append(&workspace);
        let heading = row(12);
        let titles = column(5);
        titles.set_hexpand(true);
        titles.append(&label("STM32 Flasher", "page-title"));
        titles.append(&label("Firmware yükleme ve doğrulama", "subtitle"));
        heading.append(&titles);
        let badge = label("●  Kart aranıyor", "status-pill");
        badge.set_valign(gtk::Align::Center);
        heading.append(&badge);
        workspace.append(&heading);

        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .build();
        scroll.set_margin_top(25);
        let content = column(0);
        scroll.set_child(Some(&content));
        workspace.append(&scroll);

        let device_card = column(12);
        device_card.add_css_class("card");
        device_card.append(&section("", "Kart bağlantısı"));
        let device_row = row(10);
        let device = gtk::DropDown::from_strings(&["ST-Link ve USB DFU aranıyor…"]);
        device.set_hexpand(true);
        device.set_enable_search(true);
        let refresh = button("Yenile", "secondary");
        refresh.set_tooltip_text(Some("USB DFU cihazlarını yeniden ara"));
        device_row.append(&device);
        device_row.append(&refresh);
        device_card.append(&device_row);
        let connection = wrapped("USB bağlantısı kontrol ediliyor…", "hint");
        device_card.append(&connection);
        let device_actions = row(10);
        connection.set_hexpand(true);
        device_card.remove(&connection);
        device_actions.append(&connection);
        let inspect = button("Bağlantıyı denetle", "compact");
        inspect.set_tooltip_text(Some("Flash'a yazmadan hedefi denetler. SWD bağlantısı çalışan programı kısa süre etkileyebilir."));
        let usb_setup = button("USB erişimini aç", "compact");
        usb_setup.set_visible(false);
        device_actions.append(&inspect);
        device_actions.append(&usb_setup);
        device_card.append(&device_actions);
        content.append(&device_card);

        let file_card = column(10);
        file_card.add_css_class("card");
        file_card.append(&section("", "Firmware dosyası"));
        let file_zone = row(15);
        file_zone.add_css_class("file-zone");
        let icon = label("BIN", "file-type");
        icon.set_xalign(0.5);
        icon.set_valign(gtk::Align::Center);
        file_zone.append(&icon);
        let file_copy = column(5);
        file_copy.set_hexpand(true);
        let file_name = label(".bin dosyasını buraya bırakın", "file-name");
        file_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let file_meta = label("veya bilgisayarınızdan seçin", "file-meta");
        file_copy.append(&file_name);
        file_copy.append(&file_meta);
        file_zone.append(&file_copy);
        let file_button = button("Dosya seç…", "secondary");
        file_zone.append(&file_button);
        file_card.append(&file_zone);
        let configuration = row(16);
        let address_group = column(4);
        address_group.append(&label("Başlangıç adresi", "field-label"));
        let address = gtk::Entry::builder()
            .text("0x08000000")
            .width_chars(15)
            .max_width_chars(17)
            .build();
        address.add_css_class("mono");
        address.set_tooltip_text(Some(
            "Dosyanın derlendiği adres. Çoğu uygulama için 0x08000000.",
        ));
        address_group.append(&address);
        configuration.append(&address_group);
        let address_help = wrapped(
            "Dosyanın yerleşeceği flash adresi.\nÖzel bir yerleşim kullanmıyorsanız değiştirmeyin.",
            "hint",
        );
        address_help.set_valign(gtk::Align::End);
        address_help.set_hexpand(true);
        address_help.set_margin_bottom(10);
        configuration.append(&address_help);
        file_card.append(&configuration);
        let validation = wrapped("", "danger-text");
        validation.set_visible(false);
        file_card.append(&validation);
        let metrics = row(16);
        metrics.add_css_class("plan-strip");
        let (size_group, size) = metric("—", "DOSYA BOYUTU");
        let (sectors_group, sector_count) = metric("—", "ETKİLENEN SEKTÖR");
        let (preserved_group, preserved) = metric("—", "KORUNACAK VERİ");
        metrics.append(&size_group);
        metrics.append(&sectors_group);
        metrics.append(&preserved_group);
        file_card.append(&metrics);
        let sector_map = row(4);
        sector_map.set_homogeneous(true);
        for n in 0..12 {
            let cell = label(&n.to_string(), "sector");
            cell.set_xalign(0.5);
            sector_map.append(&cell);
        }
        file_card.append(&sector_map);
        file_card.append(&label(
            "Flash sektörleri · seçili aralık yükleme sırasında yedeklenir",
            "hint",
        ));
        content.append(&file_card);

        let backups = row(9);
        backups.set_margin_bottom(16);
        let backup_copy = column(4);
        backup_copy.set_hexpand(true);
        backup_copy.append(&label("Otomatik yedek", "field-label"));
        let backup_directory = glib::user_special_dir(glib::UserDirectory::Documents)
            .unwrap_or_else(glib::user_data_dir)
            .join("STM32 Flasher")
            .join("Yedekler");
        let backup_label = label(&backup_directory.to_string_lossy(), "hint");
        backup_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        backup_label.set_selectable(true);
        backup_copy.append(&backup_label);
        backups.append(&backup_copy);
        let backup_button = button("Değiştir…", "ghost");
        backups.append(&backup_button);
        content.append(&backups);

        let notice = column(5);
        notice.add_css_class("notice");
        let notice_title = label("Kartı DFU moduna alın", "notice-title");
        let notice_body = wrapped("BOOT0=1 ve BOOT1=0 ayarlayıp RESET'e basın. Veri aktarabilen bir USB kablosu kullanın.", "notice-body");
        notice.append(&notice_title);
        notice.append(&notice_body);
        content.append(&notice);

        let log = gtk::TextBuffer::new(None::<&gtk::TextTagTable>);
        let log_view = gtk::TextView::with_buffer(&log);
        log_view.set_editable(false);
        log_view.set_cursor_visible(false);
        log_view.set_monospace(true);
        log_view.set_wrap_mode(gtk::WrapMode::WordChar);
        log_view.add_css_class("log");
        let log_scroll = gtk::ScrolledWindow::builder()
            .min_content_height(120)
            .max_content_height(180)
            .child(&log_view)
            .build();
        let log_content = column(8);
        log_content.append(&log_scroll);
        let log_actions = row(8);
        let copy_log = button("Kaydı kopyala", "compact");
        let open_backup = button("Yedeği göster", "compact");
        open_backup.set_sensitive(false);
        log_actions.append(&copy_log);
        log_actions.append(&open_backup);
        log_content.append(&log_actions);
        let log_expander = gtk::Expander::new(Some("İşlem kaydı"));
        log_expander.set_child(Some(&log_content));
        log_expander.set_margin_top(16);
        log_expander.set_margin_bottom(10);
        let log_window = gtk::Window::builder()
            .title("İşlem kaydı")
            .transient_for(&window)
            .destroy_with_parent(true)
            .hide_on_close(true)
            .default_width(760)
            .default_height(340)
            .build();
        let log_panel = column(8);
        log_panel.set_margin_start(18);
        log_panel.set_margin_end(18);
        log_panel.set_margin_top(8);
        log_panel.set_margin_bottom(18);
        log_panel.append(&log_expander);
        log_window.set_child(Some(&log_panel));

        let footer = column(10);
        footer.add_css_class("footer");
        let consent = gtk::CheckButton::with_label(
            "Kartım STM32F407VG; seçili firmware'i yüklemek istiyorum.",
        );
        consent.add_css_class("confirmation");
        footer.append(&consent);
        let action_row = row(10);
        let help = button("Bağlantı yardımı", "ghost");
        action_row.append(&help);
        let log_button = button("İşlem kaydı", "ghost");
        action_row.append(&log_button);
        let spacer = column(0);
        spacer.set_hexpand(true);
        action_row.append(&spacer);
        let verify = button("Yalnızca doğrula", "secondary");
        verify.set_tooltip_text(Some(
            "Karttaki veriyi dosyayla karşılaştırır; firmware yazmaz.",
        ));
        let flash = button("Yedekle ve yükle", "primary");
        action_row.append(&verify);
        action_row.append(&flash);
        footer.append(&action_row);
        let progress = gtk::ProgressBar::new();
        progress.set_fraction(0.0);
        footer.append(&progress);
        let progress_label = label("Bir firmware dosyası seçin.", "progress-label");
        footer.append(&progress_label);
        workspace.append(&footer);

        let (sender, receiver) = mpsc::channel();
        let ui = Rc::new(Self {
            window,
            state: RefCell::new(State {
                devices: vec![],
                file: None,
                backup_directory,
                last_backup: None,
                busy: false,
                scanning: false,
            }),
            sender,
            device,
            refresh,
            inspect,
            usb_setup,
            badge,
            connection,
            transport_label,
            file_button,
            file_name,
            file_meta,
            address,
            validation,
            size,
            sector_count,
            preserved,
            sector_map,
            backup_label,
            backup_button,
            open_backup,
            help,
            consent,
            flash,
            verify,
            notice,
            notice_title,
            notice_body,
            progress,
            progress_label,
            log,
            log_expander,
            log_window,
        });
        ui.bind(&file_zone, &copy_log, &log_button);
        let weak = Rc::downgrade(&ui);
        glib::timeout_add_local(Duration::from_millis(70), move || {
            let Some(ui) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            while let Ok(event) = receiver.try_recv() {
                ui.on_event(event);
            }
            glib::ControlFlow::Continue
        });
        ui.recompute();
        ui
    }

    fn bind(
        self: &Rc<Self>,
        file_zone: &gtk::Box,
        copy_log: &gtk::Button,
        log_button: &gtk::Button,
    ) {
        let ui = self.clone();
        self.refresh.connect_clicked(move |_| ui.scan());
        let ui = self.clone();
        self.inspect
            .connect_clicked(move |_| ui.start(Kind::Inspect));
        let ui = self.clone();
        self.usb_setup.connect_clicked(move |_| ui.setup_usb());
        let ui = self.clone();
        self.file_button.connect_clicked(move |_| ui.choose_file());
        let ui = self.clone();
        self.backup_button
            .connect_clicked(move |_| ui.choose_backup());
        let ui = self.clone();
        self.address.connect_changed(move |_| {
            ui.consent.set_active(false);
            ui.recompute();
            ui.update_plan_notice();
        });
        let ui = self.clone();
        self.device.connect_selected_notify(move |_| {
            ui.consent.set_active(false);
            ui.recompute();
            ui.display_connection();
        });
        let ui = self.clone();
        self.consent.connect_toggled(move |_| ui.recompute());
        let ui = self.clone();
        self.flash.connect_clicked(move |_| ui.start(Kind::Flash));
        let ui = self.clone();
        self.verify.connect_clicked(move |_| ui.start(Kind::Verify));
        let ui = self.clone();
        self.help.connect_clicked(move |_| ui.show_help());
        let ui = self.clone();
        log_button.connect_clicked(move |_| {
            ui.log_expander.set_expanded(true);
            ui.log_window.present();
        });
        let ui = self.clone();
        copy_log.connect_clicked(move |_| {
            let text = ui.log.text(&ui.log.start_iter(), &ui.log.end_iter(), false);
            ui.window.clipboard().set_text(&text);
        });
        let ui = self.clone();
        self.open_backup.connect_clicked(move |_| {
            let path = ui.state.borrow().last_backup.clone();
            if let Some(path) = path {
                if let Some(directory) = path.parent() {
                    let uri = gio::File::for_path(directory).uri();
                    if let Err(error) =
                        gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>)
                    {
                        ui.append_log(&format!("Klasör açılamadı: {error}"));
                    }
                }
            }
        });
        let ui = self.clone();
        self.window.connect_close_request(move |_| {
            if ui.state.borrow().busy {
                ui.set_notice(
                    "İşlem devam ediyor",
                    "Aktarım tamamlanana kadar pencereyi açık tutun ve USB kablosunu çıkarmayın.",
                    None,
                );
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let ui = self.clone();
        drop.connect_drop(move |_, value, _, _| {
            if ui.state.borrow().busy {
                return false;
            }
            let Ok(files) = value.get::<gdk::FileList>() else {
                return false;
            };
            let files = files.files();
            if files.len() != 1 {
                ui.set_notice(
                    "Tek dosya seçin",
                    "Her yükleme için bir adet ham .bin dosyası bırakın.",
                    Some("error-notice"),
                );
                return false;
            }
            if let Some(path) = files[0].path() {
                ui.select_file(path);
                true
            } else {
                ui.set_notice(
                    "Dosya bilgisayarda olmalı",
                    "Uzak konumdaki dosyayı önce bilgisayarınıza kaydedip yeniden seçin.",
                    Some("error-notice"),
                );
                false
            }
        });
        file_zone.add_controller(drop);
        // Keep this controller alive through the window, including its polling
        // receiver, for the lifetime of this application window.
        let ui = self.clone();
        self.window.connect_destroy(move |_| {
            let _ = &ui;
        });
        let shortcuts = gtk::ShortcutController::new();
        let ui = self.clone();
        shortcuts.add_shortcut(gtk::Shortcut::new(
            Some(gtk::KeyvalTrigger::new(
                gdk::Key::o,
                gdk::ModifierType::CONTROL_MASK,
            )),
            Some(gtk::CallbackAction::new(move |_, _| {
                if !ui.state.borrow().busy {
                    ui.choose_file();
                }
                glib::Propagation::Stop
            })),
        ));
        let ui = self.clone();
        shortcuts.add_shortcut(gtk::Shortcut::new(
            Some(gtk::KeyvalTrigger::new(
                gdk::Key::r,
                gdk::ModifierType::CONTROL_MASK,
            )),
            Some(gtk::CallbackAction::new(move |_, _| {
                ui.scan();
                glib::Propagation::Stop
            })),
        ));
        self.window.add_controller(shortcuts);
        self.file_button
            .set_tooltip_text(Some("Firmware dosyası seç · Ctrl+O"));
        self.refresh
            .set_tooltip_text(Some("USB DFU cihazlarını yeniden ara · Ctrl+R"));
    }

    fn append_log(&self, text: &str) {
        let timestamp = glib::DateTime::now_local()
            .ok()
            .and_then(|time| time.format("%H:%M:%S").ok())
            .map(|v| v.to_string())
            .unwrap_or_default();
        self.log
            .insert(&mut self.log.end_iter(), &format!("[{timestamp}] {text}\n"));
    }

    fn set_notice(&self, title: &str, body: &str, class: Option<&str>) {
        self.notice.remove_css_class("error-notice");
        self.notice.remove_css_class("success-notice");
        if let Some(class) = class {
            self.notice.add_css_class(class);
        }
        self.notice_title.set_text(title);
        self.notice_body.set_text(body);
    }

    fn selected_device(&self) -> Option<Connection> {
        self.state
            .borrow()
            .devices
            .get(self.device.selected() as usize)
            .cloned()
    }

    fn current_image(&self) -> anyhow::Result<Image> {
        let state = self.state.borrow();
        let path = state
            .file
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Bir firmware dosyası seçin."))?;
        Image::from_file(path, parse_address(&self.address.text())?)
    }

    fn recompute(&self) {
        let state = self.state.borrow();
        let busy = state.busy;
        let scanning = state.scanning;
        let has_file = state.file.is_some();
        let device = state.devices.get(self.device.selected() as usize);
        let compatible = device.is_some_and(|device| device.compatible() && device.accessible())
            && (state.devices.len() == 1 || device.is_some_and(|d| d.serial().is_some()));
        let needs_permission = device.is_some_and(|device| !device.accessible());
        drop(state);
        let image = self.current_image();
        self.validation.set_visible(has_file && image.is_err());
        if let Err(ref error) = image {
            self.validation.set_text(&error.to_string());
        }
        let mut child = self.sector_map.first_child();
        while let Some(cell) = child {
            cell.remove_css_class("sector-active");
            child = cell.next_sibling();
        }
        if let Ok(image) = &image {
            self.size.set_text(&format_size(image.data.len()));
            self.sector_count.set_text(&image.sectors.len().to_string());
            let backed_up: usize = image.sectors.iter().map(|sector| sector.len).sum();
            self.preserved
                .set_text(&format_size(backed_up - image.data.len()));
            let mut child = self.sector_map.first_child();
            let mut index = 0;
            while let Some(cell) = child {
                if image.sectors.iter().any(|sector| sector.index == index) {
                    cell.add_css_class("sector-active");
                }
                child = cell.next_sibling();
                index += 1;
            }
            if !busy {
                self.progress_label.set_text(if compatible {
                    "Hazır. Doğrulayabilir veya onaylayıp yükleyebilirsiniz."
                } else {
                    "Dosya hazır. DFU modundaki kartı bağlayın."
                });
            }
        } else {
            self.size.set_text("—");
            self.sector_count.set_text("—");
            self.preserved.set_text("—");
            if !busy {
                self.progress_label.set_text(if has_file {
                    "Dosyayı veya başlangıç adresini kontrol edin."
                } else {
                    "Bir firmware dosyası seçin."
                });
            }
        }
        self.file_button.set_sensitive(!busy);
        self.address.set_sensitive(!busy);
        self.backup_button.set_sensitive(!busy);
        self.device
            .set_sensitive(!busy && !scanning && !self.state.borrow().devices.is_empty());
        self.refresh.set_sensitive(!busy && !scanning);
        self.inspect.set_sensitive(!busy && !scanning && compatible);
        self.usb_setup.set_visible(needs_permission);
        self.usb_setup.set_sensitive(!busy && !scanning);
        let ready = !busy && !scanning && compatible && image.is_ok();
        self.consent.set_sensitive(ready);
        self.verify.set_sensitive(ready);
        self.flash.set_sensitive(ready && self.consent.is_active());
        self.flash.set_label(if busy {
            "İşlem sürüyor…"
        } else {
            "Yedekle ve yükle"
        });
    }

    fn select_file(&self, path: PathBuf) {
        if self.state.borrow().busy {
            return;
        }
        self.file_name.set_text(
            &path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        self.file_name
            .set_tooltip_text(Some(&path.to_string_lossy()));
        self.file_meta.set_text(
            &path
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        self.file_meta
            .set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        self.state.borrow_mut().file = Some(path.clone());
        self.state.borrow_mut().last_backup = None;
        self.backup_label
            .set_text(&self.state.borrow().backup_directory.to_string_lossy());
        self.open_backup.set_sensitive(false);
        self.consent.set_active(false);
        self.progress.set_fraction(0.0);
        self.append_log(&format!("Dosya seçildi: {}", path.display()));
        self.recompute();
        self.update_plan_notice();
    }

    fn update_plan_notice(&self) {
        if self.state.borrow().busy || self.state.borrow().file.is_none() {
            return;
        }
        match self.current_image() {
            Ok(image) => self.set_notice("Dosya kontrol edildi", &format!("{} · 0x{:08X}–0x{:08X}. Yükleme öncesinde {} sektörün tam yedeği kaydedilecek.", format_size(image.data.len()), image.address, image.end() - 1, image.sectors.len()), None),
            Err(error) => self.set_notice("Dosya yüklemeye uygun değil", &error.to_string(), Some("error-notice")),
        }
    }

    fn choose_file(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Ham firmware (.bin)"));
        filter.add_pattern("*.bin");
        filter.add_pattern("*.BIN");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("Firmware dosyası seçin")
            .modal(true)
            .accept_label("Dosyayı seç")
            .filters(&filters)
            .default_filter(&filter)
            .build();
        let ui = self.clone();
        dialog.open(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |result| match result {
                Ok(file) => match file.path() {
                    Some(path) => ui.select_file(path),
                    None => ui.set_notice(
                        "Dosya bilgisayarda olmalı",
                        "Uzak konumdaki dosyayı önce bilgisayarınıza kaydedin.",
                        Some("error-notice"),
                    ),
                },
                Err(error) => ui.dialog_error(&error),
            },
        );
    }

    fn choose_backup(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder()
            .title("Yedeklerin kaydedileceği klasör")
            .modal(true)
            .accept_label("Bu klasörü kullan")
            .build();
        let ui = self.clone();
        dialog.select_folder(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |result| {
                if ui.state.borrow().busy {
                    return;
                }
                match result {
                    Ok(file) => {
                        if let Some(path) = file.path() {
                            ui.backup_label.set_text(&path.to_string_lossy());
                            ui.backup_label
                                .set_tooltip_text(Some(&path.to_string_lossy()));
                            ui.state.borrow_mut().backup_directory = path;
                            ui.consent.set_active(false);
                            ui.recompute();
                        } else {
                            ui.set_notice(
                                "Yerel bir klasör seçin",
                                "Yedeklerinizi bilgisayarınızdaki bir klasöre kaydedin.",
                                Some("error-notice"),
                            );
                        }
                    }
                    Err(error) => ui.dialog_error(&error),
                }
            },
        );
    }

    fn dialog_error(&self, error: &glib::Error) {
        if error.matches(gio::IOErrorEnum::Cancelled)
            || error.matches(gtk::DialogError::Dismissed)
            || error.matches(gtk::DialogError::Cancelled)
        {
            return;
        }
        self.set_notice("Dosya penceresi açılamadı", "Yeniden deneyin veya firmware dosyasını ana pencereye sürükleyin. Ayrıntılar işlem kaydında.", Some("error-notice"));
        self.append_log(&format!("Dosya seçici: {error}"));
    }

    fn scan(&self) {
        if self.state.borrow().busy || self.state.borrow().scanning {
            return;
        }
        self.state.borrow_mut().scanning = true;
        self.consent.set_active(false);
        self.badge.set_text("●  Aranıyor");
        self.badge.remove_css_class("status-connected");
        self.refresh.set_label("Aranıyor…");
        self.recompute();
        job::scan(self.sender.clone());
    }

    fn display_connection(&self) {
        self.badge.remove_css_class("status-connected");
        let Some(device) = self.selected_device() else {
            self.transport_label.set_text("ST-Link / USB DFU");
            self.badge.set_text("●  Kart bağlı değil");
            self.connection
                .set_text("ST-Link veya USB DFU bağlantısını takıp Yenile'ye basın.");
            self.set_notice("Kart bekleniyor", "ST-Link girişini doğrudan kullanabilirsiniz. Yerel USB DFU için BOOT0=1 ve RESET gerekir.", None);
            return;
        };
        self.transport_label.set_text(if device.is_stlink() {
            "ST-Link / SWD"
        } else {
            "USB DFU\n0483:DF11"
        });
        if !device.accessible() {
            self.badge.set_text("●  ST-Link bulundu · İzin gerekli");
            self.connection
                .set_text("ST-Link takılı. Linux cihazı açma izni vermiyor.");
            self.set_notice("ST-Link bulundu; USB erişimi kapalı", "USB erişimini aç düğmesiyle bir defalık Linux izin kuralını kurun. Sistem yönetici doğrulaması isteyecek; ardından bağlantıyı denetleyin.", None);
        } else if device.is_stlink() {
            self.badge.set_text("●  ST-Link bağlı");
            self.badge.add_css_class("status-connected");
            self.connection.set_text(
                "ST-Link üzerinden SWD · BOOT0=0. Hedefi Bağlantıyı denetle ile kontrol edin.",
            );
            self.set_notice("ST-Link programlayıcı hazır", "Bu bağlantıda DFU moduna gerek yok. İşlemci ailesi ve flash boyutu hedefe bağlanınca denetlenir.", None);
        } else if device.compatible() {
            self.badge.set_text("●  USB DFU bağlı");
            self.badge.add_css_class("status-connected");
            self.connection
                .set_text("USB DFU yükleyicisi hazır · 1 MiB flash yerleşimi uyumlu.");
            self.set_notice(
                "USB DFU bulundu",
                "Yüklemeden önce kart üzerindeki STM32F407VG işaretini kontrol edin.",
                None,
            );
        } else {
            self.badge.set_text("●  Desteklenmeyen hedef");
            self.connection
                .set_text("Flash yerleşimi STM32F407VG ile uyuşmuyor.");
            self.set_notice(
                "Kart desteklenmiyor",
                "Bu belleğe yazma kapalı.",
                Some("error-notice"),
            );
        }
    }

    fn setup_usb(&self) {
        if self.state.borrow().busy || self.state.borrow().scanning {
            return;
        }
        let helper = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                exe.parent()?
                    .parent()
                    .map(|root| root.join("setup-usb-access"))
            })
            .filter(|path| path.is_file())
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("setup-usb-access"));
        self.state.borrow_mut().busy = true;
        self.consent.set_active(false);
        self.recompute();
        self.progress_label
            .set_text("Linux yönetici doğrulaması bekleniyor…");
        self.set_notice("USB erişimi ayarlanıyor", "Sistem penceresindeki yönetici doğrulamasını tamamlayın. Kartın flash belleğine erişilmiyor.", None);
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let result = std::process::Command::new("pkexec")
                .arg("/bin/sh")
                .arg(helper)
                .output()
                .map_err(|error| error.to_string())
                .and_then(|output| {
                    if output.status.success() {
                        Ok(())
                    } else {
                        Err(String::from_utf8_lossy(&output.stderr).into_owned())
                    }
                });
            let _ = sender.send(Event::UsbSetup(result));
        });
    }

    fn start(&self, kind: Kind) {
        if self.state.borrow().busy || self.state.borrow().scanning {
            return;
        }
        if kind == Kind::Flash && !self.consent.is_active() {
            return;
        }
        let image = if kind == Kind::Inspect {
            None
        } else {
            match self.current_image() {
                Ok(image) => Some(image),
                Err(_) => {
                    self.recompute();
                    return;
                }
            }
        };
        let Some(device) = self.selected_device() else {
            return;
        };
        if !device.compatible() || !device.accessible() {
            return;
        }
        let state = self.state.borrow();
        let file = state.file.clone();
        let request = job::Request {
            kind,
            file,
            image,
            connection: device,
            backup_directory: state.backup_directory.clone(),
        };
        drop(state);
        self.state.borrow_mut().busy = true;
        self.state.borrow_mut().last_backup = None;
        self.open_backup.set_sensitive(false);
        self.progress.set_fraction(0.0);
        self.consent.set_active(false);
        self.recompute();
        self.set_notice(
            if kind == Kind::Flash {
                "Yükleme sürüyor"
            } else if kind == Kind::Verify {
                "Firmware doğrulanıyor"
            } else {
                "Hedef bağlantısı denetleniyor"
            },
            "USB bağlantısını ve kartın gücünü koruyun. İlerleme aşağıda gösteriliyor.",
            None,
        );
        self.append_log(if kind == Kind::Flash {
            "Yedekleme, yazma ve tam sektör doğrulaması başlatıldı."
        } else if kind == Kind::Verify {
            "Salt okunur doğrulama başlatıldı."
        } else {
            "Programlayıcı ve hedef işlemci denetimi başlatıldı; flash'a yazılmayacak."
        });
        job::start(request, self.sender.clone());
    }

    fn on_event(&self, event: Event) {
        match event {
            Event::UsbSetup(result) => {
                self.state.borrow_mut().busy = false;
                match result {
                    Ok(()) => {
                        self.append_log("USB erişim kuralı kuruldu.");
                        self.scan();
                    }
                    Err(error) => {
                        self.set_notice("USB izni tamamlanamadı", "Yönetici doğrulaması iptal edilmiş veya kurulum başarısız olmuş olabilir. Yeniden deneyebilirsiniz.", Some("error-notice"));
                        self.append_log(&error);
                        self.recompute();
                    }
                }
            }
            Event::Devices(result) => {
                self.state.borrow_mut().scanning = false;
                self.refresh.set_label("Yenile");
                match result {
                    Ok(devices) => {
                        let names: Vec<String> = devices.iter().map(Connection::label).collect();
                        let strings: Vec<&str> = names.iter().map(String::as_str).collect();
                        let model = if strings.is_empty() {
                            gtk::StringList::new(&["ST-Link veya USB DFU kartı bulunamadı"])
                        } else {
                            gtk::StringList::new(&strings)
                        };
                        let count = devices.len();
                        self.state.borrow_mut().devices = devices;
                        self.device.set_model(Some(&model));
                        self.device.set_selected(0);
                        self.display_connection();
                        self.append_log(&format!("USB taraması: {count} desteklenen bağlantı."));
                    }
                    Err(error) => {
                        self.state.borrow_mut().devices.clear();
                        self.device.set_model(Some(&gtk::StringList::new(&[
                            "USB taraması tamamlanamadı",
                        ])));
                        self.badge.set_text("●  USB erişimi yok");
                        self.badge.remove_css_class("status-connected");
                        self.connection
                            .set_text("USB erişimini kontrol edin. Ayrıntılar işlem kaydında.");
                        self.set_notice("USB taraması tamamlanamadı", "Kart bağlantısını ve USB erişim izinlerini kontrol edip yeniden deneyin.", Some("error-notice"));
                        self.append_log(&error);
                    }
                }
                self.recompute();
            }
            Event::Status(message, fraction) => {
                self.progress.set_fraction(fraction.clamp(0.0, 1.0));
                self.progress_label.set_text(&message);
                self.append_log(&message);
            }
            Event::Backup(path) => {
                self.backup_label.set_text(&path.to_string_lossy());
                self.backup_label
                    .set_tooltip_text(Some(&path.to_string_lossy()));
                self.append_log(&format!("Orijinal sektör yedeği: {}", path.display()));
                self.state.borrow_mut().last_backup = Some(path);
                self.open_backup.set_sensitive(true);
            }
            Event::Finished {
                kind,
                result,
                backup,
            } => {
                let inspection_description = self.progress_label.text().to_string();
                self.state.borrow_mut().busy = false;
                self.state.borrow_mut().last_backup = backup.clone();
                self.consent.set_active(false);
                self.recompute();
                self.open_backup.set_sensitive(backup.is_some());
                match result {
                    Ok(()) => {
                        self.progress.set_fraction(1.0);
                        if kind == Kind::Flash {
                            self.set_notice("Yükleme ve doğrulama tamamlandı", "Şimdi BOOT0=0 konumuna alın ve RESET'e basın. Orijinal sektörlerin yedeği kaydedildi.", Some("success-notice"));
                        } else if kind == Kind::Inspect {
                            self.set_notice(
                                "Hedef bağlantısı doğrulandı",
                                &inspection_description,
                                Some("success-notice"),
                            );
                        } else {
                            self.set_notice("Firmware eşleşiyor", "Karttan okunan baytlar seçtiğiniz dosyayla aynı. Kartın flash içeriği değiştirilmedi.", Some("success-notice"));
                        }
                        self.progress_label.set_text("İşlem tamamlandı.");
                        self.append_log("İşlem başarıyla tamamlandı.");
                    }
                    Err(error) => {
                        let (title, body) = job::friendly_error(&error, kind, backup.is_some());
                        self.set_notice(title, body, Some("error-notice"));
                        self.progress_label
                            .set_text("İşlem tamamlanamadı. Açıklama ve kayıtları kontrol edin.");
                        self.append_log(&error);
                        self.log_expander.set_expanded(true);
                    }
                }
            }
        }
    }

    fn show_help(&self) {
        let dialog = gtk::Window::builder()
            .title("Bağlantı ve kurtarma")
            .transient_for(&self.window)
            .modal(true)
            .default_width(570)
            .default_height(560)
            .build();
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        let content = column(14);
        content.set_margin_top(26);
        content.set_margin_bottom(26);
        content.set_margin_start(28);
        content.set_margin_end(28);
        content.append(&label("USB ile bağlantı", "page-title"));
        content.append(&wrapped("ST-Link: Kabloyu ST-Link USB girişine takın. BOOT0=0 olsun. DFU moduna gerek yoktur. Yenile ve ardından Bağlantıyı denetle ile hedefi kontrol edin. SWD bağlantısı çalışan programı kısa süre etkileyebilir.\n\nUSB DFU: Kartın yerel USB OTG FS girişini kullanın. BOOT0=1, BOOT1=0 ayarlayıp RESET'e basın.\n\nYükleme bittikten sonra BOOT0=0 konumunda RESET'e basın.", "notice-body"));
        content.append(&label("Erişim sorunu", "section-title"));
        content.append(&wrapped("Linux cihazı görüp erişimi engelliyorsa ana penceredeki USB erişimini aç düğmesini kullanın. Bu işlem yalnızca STM32 DFU ve ST-LINK/V2.1 için erişim kuralı kurar, sistem yönetici doğrulaması ister. Uygulama normal kullanıcı olarak çalışır.", "notice-body"));
        content.append(&label("Yükleme yarıda kaldıysa", "section-title"));
        content.append(&wrapped("ST-Link bağlantısını yeniden kurun veya kullandıysanız kartı DFU moduna alın. İşlem kaydındaki 'Yedeği göster' ile orijinal .bin yedeğini bulun. Bu dosyayı firmware olarak seçin; dosya adındaki 0x080… sektör başlangıç adresini Başlangıç adresi alanına yazıp yükleyin. Yedek yalnızca etkilenen sektörleri içerir.\n\nGüç kesintisinde güncelleme yarım kalabilir. Bu sürümün gerçek STM32F407VG üzerinde doğrulanması henüz yapılmadı.", "notice-body"));
        let close = button("Anladım", "primary");
        close.set_halign(gtk::Align::End);
        content.append(&close);
        let weak = dialog.downgrade();
        close.connect_clicked(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.close();
            }
        });
        scroll.set_child(Some(&content));
        dialog.set_child(Some(&scroll));
        dialog.present();
    }
}

fn format_size(bytes: usize) -> String {
    if bytes == 0 {
        "0 bayt".into()
    } else if bytes < 1024 {
        format!("{bytes} bayt")
    } else if bytes == FLASH_SIZE {
        "1 MiB".into()
    } else {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    }
}

fn snapshot(window: &impl IsA<gtk::Window>, path: &Path) -> anyhow::Result<()> {
    let window = window.as_ref();
    anyhow::ensure!(
        window.is_mapped() && window.width() > 0 && window.height() > 0,
        "Pencere henüz çizilmedi."
    );
    let paintable = gtk::WidgetPaintable::new(Some(window));
    // A window can be occluded by a native dialog during automated capture.
    // Allocate its root at the current client size before taking the snapshot.
    if let Some(child) = window.child() {
        child.allocate(window.width(), window.height(), -1, None);
    }
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, window.width() as f64, window.height() as f64);
    let node = snapshot
        .to_node()
        .or_else(|| {
            let child = window.child()?;
            let snapshot = gtk::Snapshot::new();
            window.snapshot_child(&child, &snapshot);
            snapshot.to_node()
        })
        .ok_or_else(|| anyhow::anyhow!("Pencere görüntüsü oluşturulamadı."))?;
    let renderer = window
        .renderer()
        .ok_or_else(|| anyhow::anyhow!("Pencere çizicisi bulunamadı."))?;
    renderer.render_texture(&node, None).save_to_png(path)?;
    Ok(())
}

fn ui_check(ui: &Rc<Ui>, directory: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(directory)?;
    let firmware = directory.join("ui-test-only.bin");
    std::fs::write(&firmware, [0x42; 1025])?;
    ui.select_file(firmware);
    assert!(
        !ui.flash.is_sensitive() && !ui.verify.is_sensitive(),
        "No hardware: actions disabled"
    );
    ui.state.borrow_mut().devices = vec![DeviceInfo {
        bus: 1,
        address: 1,
        serial: Some("UI-TEST-ONLY".into()),
        layout: "@Internal Flash /0x08000000/04*016Kg,01*064Kg,07*128Kg".into(),
        transfer_size: 2048,
    }
    .into()];
    ui.device.set_model(Some(&gtk::StringList::new(&[
        "UI TEST · Donanıma erişilmez",
    ])));
    ui.device.set_selected(0);
    ui.recompute();
    assert!(ui.verify.is_sensitive());
    assert!(!ui.flash.is_sensitive());
    ui.consent.set_active(true);
    assert!(ui.flash.is_sensitive());
    ui.dialog_error(&glib::Error::new(gtk::DialogError::Dismissed, "dismissed"));
    assert!(
        ui.current_image().is_ok(),
        "Cancel keeps the selected firmware"
    );
    ui.address.set_text("0x1000");
    assert!(!ui.verify.is_sensitive() && !ui.flash.is_sensitive());
    assert!(ui.validation.is_visible());
    ui.address.set_text("0x08000000");
    assert!(ui.verify.is_sensitive());
    assert!(!ui.flash.is_sensitive());
    ui.state.borrow_mut().busy = true;
    ui.recompute();
    assert!(
        !ui.file_button.is_sensitive() && !ui.refresh.is_sensitive() && !ui.address.is_sensitive()
    );
    assert!(
        ui.window.emit_by_name::<bool>("close-request", &[]),
        "Closing is blocked during an active transfer"
    );
    ui.state.borrow_mut().busy = false;
    ui.state.borrow_mut().devices.clear();
    ui.device.set_model(Some(&gtk::StringList::new(&[
        "DFU modunda kart bulunamadı",
    ])));
    ui.device.set_selected(0);
    ui.on_event(Event::Finished {
        kind: Kind::Verify,
        result: Err("read mismatch".into()),
        backup: None,
    });
    assert!(ui.notice_body.text().contains("silmez"));
    ui.log_expander.set_expanded(false);
    ui.on_event(Event::Devices(Ok(vec![])));
    ui.recompute();
    assert!(!ui.flash.is_sensitive() && !ui.verify.is_sensitive());
    let probe = probe_rs::probe::DebugProbeInfo::new(
        "ST-LINK/V2.1",
        0x0483,
        0x374b,
        Some("UI-TEST-STLINK".into()),
        &probe_rs::probe::stlink::StLinkFactory,
        None,
        false,
    );
    ui.on_event(Event::Devices(Ok(vec![Connection::StLink(
        stm32_flasher::stlink::StLinkInfo {
            probe: probe.clone(),
            accessible: false,
        },
    )])));
    assert!(ui.badge.text().contains("ST-Link"));
    assert!(ui.usb_setup.is_visible());
    assert!(!ui.inspect.is_sensitive() && !ui.verify.is_sensitive() && !ui.flash.is_sensitive());
    ui.on_event(Event::Devices(Ok(vec![Connection::StLink(
        stm32_flasher::stlink::StLinkInfo {
            probe,
            accessible: true,
        },
    )])));
    assert!(ui.inspect.is_sensitive() && ui.verify.is_sensitive());
    assert!(!ui.usb_setup.is_visible() && !ui.flash.is_sensitive());
    ui.on_event(Event::Devices(Ok(vec![])));
    ui.show_help();
    let help = gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
        .find(|window| {
            window
                .title()
                .is_some_and(|title| title == "Bağlantı ve kurtarma")
        })
        .expect("Help window opens");
    help.close();
    ui.log_expander.set_expanded(true);
    ui.log_window.present();
    assert!(ui.log_window.is_visible());
    ui.log_window.close();
    ui.window.present();
    ui.window.queue_draw();
    println!("UI CHECK PASSED: file validation, cancel, consent, address, busy controls, close guard, verify error, missing device, help and log windows.");
    Ok(())
}

pub fn run() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let compact = args.iter().any(|arg| arg == "--compact");
    let grant_usb = args.iter().any(|arg| arg == "--setup-usb");
    let screenshot = args
        .windows(2)
        .find(|pair| pair[0] == "--screenshot")
        .map(|pair| PathBuf::from(&pair[1]));
    let check = args
        .windows(2)
        .find(|pair| pair[0] == "--ui-check")
        .map(|pair| PathBuf::from(&pair[1]));
    let app = gtk::Application::builder()
        .application_id("io.stm32flasher.Desktop")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_theme_name(Some("Adwaita"));
            if let Some(property) = settings.find_property("gtk-interface-color-scheme") {
                if let Some(light) = glib::EnumClass::with_type(property.value_type())
                    .and_then(|class| class.to_value_by_nick("light"))
                {
                    settings.set_property_from_value("gtk-interface-color-scheme", &light);
                }
            } else {
                settings.set_gtk_application_prefer_dark_theme(false);
            }
        }
        let css = gtk::CssProvider::new();
        css.connect_parsing_error(|_, section, error| {
            eprintln!("CSS {:?}: {error}", section.start_location())
        });
        css.load_from_data(include_str!("style.css"));
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        let ui = Ui::new(app);
        if compact {
            ui.window.set_default_size(940, 720);
        }
        ui.window.present();
        if let Some(directory) = &check {
            let ui = ui.clone();
            let directory = directory.clone();
            let app = app.clone();
            glib::timeout_add_local_once(Duration::from_millis(550), move || {
                if let Err(error) = ui_check(&ui, &directory) {
                    eprintln!("UI CHECK FAILED: {error:#}");
                    std::process::exit(1);
                }
                let ui = ui.clone();
                glib::timeout_add_local_once(Duration::from_millis(250), move || {
                    if let Err(error) = snapshot(&ui.window, &directory.join("window.png")) {
                        eprintln!("Screenshot failed: {error:#}");
                        std::process::exit(1);
                    }
                    app.quit();
                });
            });
        } else {
            ui.scan();
            if grant_usb {
                let ui = ui.clone();
                glib::timeout_add_local(Duration::from_millis(300), move || {
                    if ui.state.borrow().scanning {
                        return glib::ControlFlow::Continue;
                    }
                    ui.setup_usb();
                    glib::ControlFlow::Break
                });
            }
            if let Some(path) = &screenshot {
                let ui = ui.clone();
                let path = path.clone();
                let app = app.clone();
                glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                    if let Err(error) = snapshot(&ui.window, &path) {
                        eprintln!("Screenshot failed: {error:#}");
                        std::process::exit(1);
                    }
                    app.quit();
                });
            }
        }
    });
    app.run_with_args(&["stm32-flasher"])
}
