use eframe::egui::{self, Color32, Margin, RichText, Rounding, Stroke, Vec2};
use std::fs;

pub const APP_ICON_RGBA: &[u8] = include_bytes!("../../assets/app_icon_64.rgba");

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg_canvas: Color32,
    pub bg_card: Color32,
    pub bg_subtle: Color32,
    pub bg_input: Color32,
    pub border: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub warning: Color32,
    pub warning_soft: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            bg_canvas: Color32::from_rgb(13, 17, 23),
            bg_card: Color32::from_rgb(21, 27, 36),
            bg_subtle: Color32::from_rgb(28, 36, 48),
            bg_input: Color32::from_rgb(15, 21, 29),
            border: Color32::from_rgb(42, 53, 70),
            text_primary: Color32::from_rgb(235, 241, 248),
            text_secondary: Color32::from_rgb(142, 158, 179),
            accent: Color32::from_rgb(14, 165, 233),
            accent_soft: Color32::from_rgb(14, 48, 70),
            success: Color32::from_rgb(16, 185, 129),
            success_soft: Color32::from_rgb(12, 54, 44),
            danger: Color32::from_rgb(244, 63, 94),
            danger_soft: Color32::from_rgb(66, 20, 32),
            warning: Color32::from_rgb(245, 158, 11),
            warning_soft: Color32::from_rgb(64, 42, 12),
        }
    }

    pub fn light() -> Self {
        Self {
            bg_canvas: Color32::from_rgb(243, 246, 250),
            bg_card: Color32::from_rgb(255, 255, 255),
            bg_subtle: Color32::from_rgb(238, 243, 249),
            bg_input: Color32::from_rgb(248, 250, 252),
            border: Color32::from_rgb(216, 224, 235),
            text_primary: Color32::from_rgb(20, 29, 43),
            text_secondary: Color32::from_rgb(100, 116, 139),
            accent: Color32::from_rgb(2, 132, 199),
            accent_soft: Color32::from_rgb(224, 242, 254),
            success: Color32::from_rgb(5, 150, 105),
            success_soft: Color32::from_rgb(209, 250, 229),
            danger: Color32::from_rgb(225, 29, 72),
            danger_soft: Color32::from_rgb(255, 228, 230),
            warning: Color32::from_rgb(217, 119, 6),
            warning_soft: Color32::from_rgb(254, 243, 199),
        }
    }
}

pub fn apply_modern_theme(ctx: &egui::Context, dark: bool) {
    let pal = if dark { Palette::dark() } else { Palette::light() };
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.panel_fill = pal.bg_canvas;
    visuals.window_fill = pal.bg_card;
    visuals.extreme_bg_color = pal.bg_input;
    visuals.faint_bg_color = pal.bg_subtle;
    visuals.window_rounding = Rounding::same(12.0);
    visuals.window_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.selection.bg_fill = pal.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0_f32, pal.accent);

    visuals.widgets.noninteractive.bg_fill = pal.bg_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.noninteractive.rounding = Rounding::same(8.0);

    visuals.widgets.inactive.bg_fill = pal.bg_subtle;
    visuals.widgets.inactive.weak_bg_fill = pal.bg_subtle;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.inactive.rounding = Rounding::same(7.0);

    visuals.widgets.hovered.bg_fill = if dark {
        Color32::from_rgb(38, 49, 66)
    } else {
        Color32::from_rgb(226, 234, 244)
    };
    visuals.widgets.hovered.weak_bg_fill = visuals.widgets.hovered.bg_fill;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.hovered.rounding = Rounding::same(7.0);

    visuals.widgets.active.bg_fill = pal.accent_soft;
    visuals.widgets.active.weak_bg_fill = pal.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.active.rounding = Rounding::same(7.0);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 7.0);
    style.spacing.button_padding = Vec2::new(12.0, 5.5);
    style.spacing.window_margin = Margin::same(14.0);
    style.spacing.interact_size.y = 26.0;
    ctx.set_style(style);
}

pub fn install_cjk_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyh.ttf",
        r"C:\Windows\Fonts\msyhl.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            fonts
                .font_data
                .insert("win_cjk".to_owned(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "win_cjk".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("win_cjk".to_owned());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

pub fn card_frame(pal: Palette) -> egui::Frame {
    egui::Frame::none()
        .fill(pal.bg_card)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::symmetric(14.0, 11.0))
}

pub fn pill_badge(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(99.0))
        .inner_margin(Margin::symmetric(8.0, 2.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).size(12.0).strong());
        });
}

pub fn segment_btn_resp(
    ui: &mut egui::Ui,
    selected: bool,
    label: &str,
    pal: Palette,
) -> egui::Response {
    let (fill, text_col, stroke) = if selected {
        (pal.accent_soft, pal.accent, Stroke::new(1.0_f32, pal.accent))
    } else {
        (pal.bg_input, pal.text_secondary, Stroke::new(1.0_f32, pal.border))
    };
    let btn = egui::Button::new(RichText::new(label).color(text_col).size(12.5))
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(6.0));
    ui.add(btn)
}

pub fn segment_btn(ui: &mut egui::Ui, selected: bool, label: &str, pal: Palette) -> bool {
    segment_btn_resp(ui, selected, label, pal).clicked()
}

pub fn toggle_pill(
    ui: &mut egui::Ui,
    value: &mut bool,
    label: &str,
    pal: Palette,
) -> egui::Response {
    let (fill, text_col, stroke, prefix) = if *value {
        (pal.accent_soft, pal.accent, Stroke::new(1.0_f32, pal.accent), "● ")
    } else {
        (pal.bg_input, pal.text_secondary, Stroke::new(1.0_f32, pal.border), "○ ")
    };
    let btn = egui::Button::new(RichText::new(format!("{}{}", prefix, label)).color(text_col).size(12.5))
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(99.0));
    let resp = ui.add(btn);
    if resp.clicked() {
        *value = !*value;
    }
    resp
}

pub fn primary_btn(ui: &mut egui::Ui, enabled: bool, label: &str, bg: Color32) -> bool {
    let fill = if enabled {
        bg
    } else {
        Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 80)
    };
    let btn = egui::Button::new(RichText::new(label).color(Color32::WHITE).strong().size(13.0))
        .fill(fill)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(8.0))
        .min_size(Vec2::new(0.0, 30.0));
    ui.add_enabled(enabled, btn).clicked()
}
