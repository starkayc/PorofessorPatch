//! The window.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, CornerRadius, CursorIcon, FontData,
    FontDefinitions, FontFamily, FontId, Frame, Id, Image, Layout, Margin, Rect, Response,
    RichText, Role, Sense, Stroke, StrokeKind, TextureHandle, Theme, Ui, UiBuilder, Vec2,
    ViewportBuilder, WidgetInfo, emath::easing, pos2, vec2,
};
use porofessor_patch::{Error, State, Storage};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;

use crate::system;

struct Palette {
    window: Color32,
    text: Color32,
    muted: Color32,
    amber: Color32,
    red: Color32,
    /// The groove of the control under the map.
    groove: Color32,
    map: Color32,
    map_bar: Color32,
    map_mark: Color32,
    map_row: Color32,
}

// The navy, blue and gold of Porofessor itself.
const DARK: Palette = Palette {
    window: Color32::from_rgb(0x1F, 0x29, 0x37),
    text: Color32::from_rgb(0xE9, 0xEE, 0xF5),
    muted: Color32::from_rgb(0xB4, 0xC0, 0xD1),
    amber: Color32::from_rgb(0xFF, 0xC9, 0x4D),
    red: Color32::from_rgb(0xFF, 0x9B, 0x8F),
    groove: Color32::from_rgb(0x12, 0x1A, 0x25),
    map: Color32::from_rgb(0x2F, 0x3B, 0x4D),
    map_bar: Color32::from_rgb(0x26, 0x31, 0x42),
    map_mark: Color32::from_rgb(0x5D, 0x6D, 0x84),
    map_row: Color32::from_rgb(0x46, 0x56, 0x6E),
};

const LIGHT: Palette = Palette {
    window: Color32::from_rgb(0xEE, 0xF3, 0xF8),
    text: Color32::from_rgb(0x1B, 0x27, 0x36),
    muted: Color32::from_rgb(0x4C, 0x5B, 0x6E),
    amber: Color32::from_rgb(0x85, 0x54, 0x00),
    red: Color32::from_rgb(0xB3, 0x26, 0x1A),
    groove: Color32::from_rgb(0xD3, 0xDD, 0xE8),
    map: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    map_bar: Color32::from_rgb(0xDD, 0xE6, 0xEF),
    map_mark: Color32::from_rgb(0xA9, 0xB8, 0xC9),
    map_row: Color32::from_rgb(0xD5, 0xDF, 0xEA),
};

const BLUE: Color32 = Color32::from_rgb(0x2B, 0xA0, 0xCC);
const ON_BLUE: Color32 = Color32::from_rgb(0x04, 0x20, 0x2C);
const GOLD: Color32 = Color32::from_rgb(0xFF, 0xC9, 0x4D);
const ON_GOLD: Color32 = Color32::from_rgb(0x3D, 0x2A, 0x00);

const RECHECK: Duration = Duration::from_secs(2);
const CONTENT: Vec2 = vec2(364.0, 404.0);
const PORO: Vec2 = vec2(92.0, 87.5);
const HEADER: f32 = 96.0;
const MAP: f32 = 196.0;
const CONTROL: f32 = 46.0;

// Seconds.
const HOVER: f32 = 0.12;
const SLIDE: f32 = 0.45;

pub fn run(storage: Storage) -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("assets/icon.png is a valid PNG");
    let viewport = ViewportBuilder::default()
        .with_inner_size([396.0, 426.0])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_icon(icon);
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "PorofessorPatch",
        options,
        Box::new(move |context| {
            style(&context.egui_ctx);
            let window = match context.window_handle().map(|handle| handle.as_raw()) {
                Ok(RawWindowHandle::Win32(window)) => Some(window.hwnd.get() as HWND),
                _ => None,
            };
            Ok(Box::new(App::new(storage, window, &context.egui_ctx)))
        }),
    )
}

struct App {
    storage: Storage,
    window: Option<HWND>,
    poro: TextureHandle,
    state: Result<State, Error>,
    running: bool,
    checked: Instant,
    failure: Option<String>,
    /// The theme the title bar was last painted for.
    title_bar: Option<Theme>,
    animate: bool,
}

impl App {
    fn new(storage: Storage, window: Option<HWND>, context: &egui::Context) -> Self {
        let poro = eframe::icon_data::from_png_bytes(include_bytes!("../assets/poro.png"))
            .expect("assets/poro.png is a valid PNG");
        let size = [poro.width as usize, poro.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &poro.rgba);
        Self {
            state: storage.state(),
            storage,
            window,
            poro: context.load_texture("poro", image, egui::TextureOptions::LINEAR),
            running: system::porofessor_is_running(),
            checked: Instant::now(),
            failure: None,
            title_bar: None,
            animate: system::animations_enabled(),
        }
    }

    fn refresh(&mut self) {
        let was_running = std::mem::replace(&mut self.running, system::porofessor_is_running());
        // While it runs, its files can change halfway through a read.
        if !self.running {
            self.state = self.storage.state();
        }
        if was_running != self.running {
            self.failure = None;
        }
        self.animate = system::animations_enabled();
        self.checked = Instant::now();
    }

    fn set(&mut self, remove_ads: bool) {
        self.refresh();
        if self.running {
            return;
        }
        let result = self.storage.set(remove_ads);
        self.refresh();
        self.failure = result
            .err()
            .map(|error| format!("Nothing was changed. {error}"));
    }

    fn seconds(&self, seconds: f32) -> f32 {
        if self.animate { seconds } else { 0.0 }
    }

    /// The title and the line under it.
    fn message(&self, colors: &Palette) -> (&'static str, String, Color32) {
        let (title, detail) = match &self.state {
            Ok(State::AdsRemoved) => ("Ads are gone", "Open Porofessor to see it.".into()),
            Ok(State::AdsShown) => ("Ads are showing", "Pick Without ads to clear them.".into()),
            Ok(State::NotCreated) => (
                "No Porofessor yet",
                "Open Porofessor once, then quit it.".into(),
            ),
            // The first look can fail only because Porofessor is writing.
            Err(_) if self.running => ("Porofessor is open", String::new()),
            Err(error) => return ("Can't read the ads", error.to_string(), colors.red),
        };
        if self.running {
            let detail = "Quit Porofessor from its tray icon to change this.";
            (title, detail.into(), colors.amber)
        } else if let Some(failure) = &self.failure {
            (title, failure.clone(), colors.red)
        } else {
            (title, detail, colors.muted)
        }
    }

    fn body(&mut self, ui: &mut Ui) {
        let on = match self.state {
            Ok(State::AdsRemoved) => Some(true),
            Ok(State::AdsShown) => Some(false),
            _ => None,
        };
        // One movement drives the poro, the map and the control.
        let gone = ui.ctx().animate_bool_with_time_and_easing(
            Id::unique("gone"),
            on == Some(true),
            self.seconds(SLIDE),
            easing::cubic_out,
        );
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        self.header(ui, gone);
        ui.add_space(12.0);
        map(ui, if on.is_some() { gone } else { 1.0 }, on.is_some());
        ui.add_space(14.0);
        if let Some(remove_ads) = self.control(ui, on, gone) {
            self.set(remove_ads);
        }
    }

    fn header(&self, ui: &mut Ui, gone: f32) {
        let colors = palette(ui);
        let (title, detail, detail_color) = self.message(colors);
        ui.horizontal(|ui| {
            self.poro(ui, gone);
            ui.add_space(16.0);
            let size = vec2(ui.available_width(), HEADER);
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.set_min_size(size);
                let font = egui::TextStyle::Body.resolve(ui.style());
                let detail = ui.painter().layout(detail, font, detail_color, size.x);
                let height = ui.fonts_mut(|fonts| fonts.row_height(&bold(24.0)));
                ui.add_space(((size.y - height - 4.0 - detail.size().y) / 2.0).max(0.0));
                ui.label(RichText::new(title).font(bold(24.0)).color(colors.text));
                ui.add_space(4.0);
                ui.label(detail);
            });
        });
    }

    /// Also the button for light and dark mode. Tilts its head while there are ads.
    fn poro(&self, ui: &mut Ui, gone: f32) {
        let (cell, response) = ui.allocate_exact_size(vec2(PORO.x, HEADER), Sense::click());
        let rect = Rect::from_center_size(cell.center(), PORO);
        let dark = ui.visuals().dark_mode;
        let name = if dark {
            "Switch to light mode"
        } else {
            "Switch to dark mode"
        };
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        let seconds = self.seconds(HOVER);
        let hover = ui
            .ctx()
            .animate_bool_with_time(response.id, response.hovered(), seconds);
        Image::new(&self.poro)
            .rotate(-0.16 * (1.0 - gone), Vec2::splat(0.5))
            .paint_at(ui, rect.expand(2.0 * hover));
        focus_ring(ui, &response, cell, 14.0);
        if response.clicked() {
            ui.ctx()
                .set_theme(if dark { Theme::Light } else { Theme::Dark });
        }
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(name);
    }

    /// Returns the side that was picked, if it is not the current one.
    fn control(&self, ui: &mut Ui, on: Option<bool>, gone: f32) -> Option<bool> {
        let colors = palette(ui);
        let enabled = on.is_some() && !self.running;
        let size = vec2(ui.available_width(), CONTROL);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(Role::Switch, enabled, on == Some(true), "Remove ads")
        });
        let ready = ui.ctx().animate_bool_with_time(
            response.id.with("ready"),
            enabled,
            self.seconds(HOVER),
        );
        let opacity = 0.5 + 0.5 * ready;
        let painter = ui.painter();
        painter.rect_filled(rect, CONTROL / 2.0, colors.groove);
        focus_ring(ui, &response, rect, CONTROL / 2.0);

        let inside = rect.shrink(4.0);
        let half = vec2(inside.width() / 2.0, inside.height());
        let left = inside.left() + half.x * gone;
        let thumb = Rect::from_min_size(pos2(left, inside.top()), half);
        if on.is_some() {
            let fill = GOLD.lerp_to_gamma(BLUE, gone).gamma_multiply(opacity);
            painter.rect_filled(thumb, half.y / 2.0, fill);
        }
        let hovered = response.hover_pos().filter(|_| enabled);
        for (side, name, on_thumb) in [(false, "With ads", ON_GOLD), (true, "Without ads", ON_BLUE)]
        {
            let x = inside.left() + half.x * if side { 1.5 } else { 0.5 };
            let covered = match on {
                Some(_) if side => gone,
                Some(_) => 1.0 - gone,
                None => 0.0,
            };
            let area = Rect::from_center_size(pos2(x, inside.center().y), half);
            let idle = if hovered.is_some_and(|pointer| area.contains(pointer)) {
                colors.text
            } else {
                colors.muted
            };
            // On a faded thumb the dark text would be hard to read in dark mode.
            let on_thumb = colors.text.lerp_to_gamma(on_thumb, ready);
            let color = idle.lerp_to_gamma(on_thumb, covered);
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                name,
                bold(15.0),
                color,
            );
        }

        let clicked = response.clicked();
        let picked = response
            .interact_pointer_pos()
            .map(|at| at.x > rect.center().x);
        if enabled {
            response.on_hover_cursor(CursorIcon::PointingHand);
        }
        // Without a pointer, from the keyboard or a screen reader, it flips.
        let on = on.filter(|_| enabled && clicked)?;
        Some(picked.unwrap_or(!on)).filter(|&picked| picked != on)
    }

    fn footer(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.x = 16.0;
            let backup = self.storage.backup_dir();
            for (name, dir) in [
                ("Show storage", self.storage.dir()),
                ("Show backup", backup.as_path()),
            ] {
                if dir.exists()
                    && ui.link(name).clicked()
                    && let Err(error) = system::show_in_explorer(dir)
                {
                    self.failure = Some(format!("Explorer did not open. {error}"));
                    break;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                ui.label(concat!("v", env!("CARGO_PKG_VERSION")));
            });
        });
    }

    fn paint_title_bar(&mut self, ui: &Ui) {
        let theme = ui.ctx().theme();
        if self.title_bar != Some(theme)
            && let Some(window) = self.window
        {
            let colors = palette(ui);
            let rgb = |color: Color32| [color.r(), color.g(), color.b()];
            system::blend_title_bar(window, rgb(colors.window), rgb(colors.muted));
            self.title_bar = Some(theme);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        // Notice when Porofessor opens or closes.
        if self.checked.elapsed() >= RECHECK {
            self.refresh();
        }
        ui.ctx().request_repaint_after(RECHECK);
        self.paint_title_bar(ui);

        let margin = Margin {
            left: 16,
            right: 16,
            top: 8,
            bottom: 14,
        };
        let frame = Frame::new().fill(palette(ui).window).inner_margin(margin);
        CentralPanel::default().frame(frame).show(ui, |ui| {
            // A tiling window manager can make the window much larger than asked.
            let space = ui.max_rect();
            let content = Rect::from_center_size(space.center(), CONTENT.min(space.size()));
            ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
                self.body(ui);
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| self.footer(ui));
            });
        });
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
}

/// A small Porofessor: two ads beside the list and one over the bottom of it.
fn map(ui: &mut Ui, gone: f32, known: bool) {
    const PAD: f32 = 12.0;
    const AD: Vec2 = vec2(92.0, 58.0);
    let colors = palette(ui);
    let size = vec2(ui.available_width(), MAP);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let mut painter = ui.painter().with_clip_rect(rect);
    if !known {
        painter.multiply_opacity(0.5);
    }
    painter.rect_filled(rect, 12.0, colors.map);
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 28.0));
    let top = CornerRadius {
        nw: 12,
        ne: 12,
        sw: 0,
        se: 0,
    };
    painter.rect_filled(bar, top, colors.map_bar);
    for index in 0..4 {
        let min = pos2(bar.left() + PAD + 46.0 * index as f32, bar.center().y - 3.0);
        painter.rect_filled(
            Rect::from_min_size(min, vec2(36.0, 6.0)),
            3.0,
            colors.map_mark,
        );
    }

    let inside = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max).shrink(PAD);
    // The list grows into the room the ads leave.
    let narrow = inside.width() - AD.x - PAD;
    let width = egui::lerp(narrow..=inside.width(), gone);
    for index in 0..6 {
        let min = inside.min + vec2(0.0, 23.5 * index as f32);
        let color = if index == 0 { BLUE } else { colors.map_row };
        painter.rect_filled(Rect::from_min_size(min, vec2(width, 15.0)), 5.0, color);
    }

    let away = AD.x + 2.0 * PAD;
    let column = inside.right_top() - vec2(AD.x, 0.0);
    let banner = pos2(inside.left(), inside.bottom() - 28.0);
    for (min, size, slide) in [
        (column, AD, vec2(away, 0.0)),
        (column + vec2(0.0, AD.y + 10.0), AD, vec2(away, 0.0)),
        (banner, vec2(narrow, 28.0), vec2(0.0, 28.0 + 2.0 * PAD)),
    ] {
        let ad = Rect::from_min_size(min + slide * gone, size);
        painter.rect_filled(ad, 6.0, GOLD);
        painter.text(
            ad.center(),
            Align2::CENTER_CENTER,
            "Ad",
            bold(13.0),
            ON_GOLD,
        );
    }
}

fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: f32) {
    if response.has_focus() {
        let stroke = Stroke::new(2.0, palette(ui).text);
        ui.painter()
            .rect_stroke(rect.expand(3.0), radius + 3.0, stroke, StrokeKind::Middle);
    }
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn style(context: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    // Windows writes its own errors in the language of the PC, which can need more
    // letters than Figtree has.
    let mut fallback = fonts.families[&FontFamily::Proportional].clone();
    if let Ok(data) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        let data = FontData::from_owned(data);
        fonts.font_data.insert("segoe".into(), data.into());
        fallback.insert(0, "segoe".into());
    }
    let regular: &[u8] = include_bytes!("../assets/figtree-500.ttf");
    let bold: &[u8] = include_bytes!("../assets/figtree-700.ttf");
    for (family, name, data) in [
        (FontFamily::Proportional, "regular", regular),
        (FontFamily::Name("bold".into()), "bold", bold),
    ] {
        let data = FontData::from_static(data);
        fonts.font_data.insert(name.into(), data.into());
        let mut names = fallback.clone();
        names.insert(0, name.into());
        fonts.families.insert(family, names);
    }
    context.set_fonts(fonts);
    for (theme, colors) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        context.style_mut_of(theme, |style| {
            if let Some(font) = style.text_styles.get_mut(&egui::TextStyle::Body) {
                font.size = 14.5;
            }
            style.visuals.panel_fill = colors.window;
            style.visuals.hyperlink_color = colors.muted;
            style.visuals.widgets.noninteractive.fg_stroke.color = colors.muted;
        });
    }
}
