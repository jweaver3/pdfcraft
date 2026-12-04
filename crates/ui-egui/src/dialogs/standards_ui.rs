//! Standards ▸ PDF/A and PDF/UA: what the document declares, verifying it against PDF/A-2b or 3b
//! or PDF/UA-1, and fixing what can be fixed (Save as PDF/A, Save as PDF/UA).

use egui::{Align, Layout};
use pdfcraft_engine::a11y::pdfua::{self, Fix, Verification};
use pdfcraft_engine::pdfa::{Issue, Level};

use crate::theme::{self, Tokens};
use crate::{PdfCraftApp, widgets};

/// The dialog's state: the chosen level and the last result.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfaState {
    pub level: Level,
    pub issues: Option<Vec<Issue>>,
    pub fixed: Vec<String>,
}

impl Default for PdfaState {
    fn default() -> Self {
        PdfaState { level: Level::A2b, issues: None, fixed: Vec::new() }
    }
}

impl PdfCraftApp {
    pub fn pdfa_verify(&mut self) {
        let Some((_, id)) = self.active_ids() else { return };
        let level = self.pdfa.level;
        self.pdfa.issues = self.session.get(id).map(|d| d.pdfa_verify(level));
        self.pdfa.fixed.clear();
    }

    pub fn pdfa_convert(&mut self) {
        let level = self.pdfa.level;
        if self.apply_edit(pdfcraft_engine::Edit::ConvertPdfA { level }) {
            self.pdfa_verify();
            let left = self.pdfa.issues.as_ref().map_or(0, Vec::len);
            self.notify(if left == 0 {
                crate::i18n::fmt(
                    tl!("PdfCraft's checks now find no problems for {level}. This is not a validator result. Save to keep the changes."),
                    &[("level", level.label())],
                )
            } else if left == 1 {
                crate::i18n::fmt(tl!("Fixed what could be fixed; 1 problem remains"), &[])
            } else {
                crate::i18n::fmt(tl!("Fixed what could be fixed; {n} problems remain"), &[("n", &left.to_string())])
            });
        }
    }
}

/// The PDF/UA dialog's state: the title and language to give the document, and the last result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfuaState {
    pub title: String,
    pub language: String,
    pub result: Option<Verification>,
}

impl PdfCraftApp {
    /// Open Standards ▸ PDF/UA with the title and language the document has.
    pub fn open_pdfua(&mut self) {
        let doc = self.active_ids().and_then(|(_, id)| self.session.get(id));
        self.pdfua = PdfuaState {
            title: doc.and_then(|d| d.info_value("Title")).unwrap_or_default(),
            language: doc.and_then(|d| d.initial_view().language).unwrap_or_default(),
            result: None,
        };
        self.dialog = Some(crate::state::Dialog::PdfUa);
    }

    pub fn pdfua_verify(&mut self) {
        let Some((_, id)) = self.active_ids() else { return };
        self.pdfua.result = self.session.get(id).map(|d| d.pdfua_verify());
    }

    pub fn pdfua_convert(&mut self) {
        let given = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
        let edit = pdfcraft_engine::Edit::ConvertPdfUa { title: given(&self.pdfua.title), language: given(&self.pdfua.language) };
        if self.apply_edit(edit) {
            self.pdfua_verify();
            let left = self.pdfua.result.as_ref().map_or(0, |r| r.issues.len());
            let level = format!("PDF/UA-{}", pdfua::PART);
            self.notify(if left == 0 {
                crate::i18n::fmt(
                    tl!("PdfCraft's checks now find no problems for {level}. This is not a validator result. Save to keep the changes."),
                    &[("level", &level)],
                )
            } else if left == 1 {
                crate::i18n::fmt(tl!("Fixed what could be fixed; 1 problem remains"), &[])
            } else {
                crate::i18n::fmt(tl!("Fixed what could be fixed; {n} problems remain"), &[("n", &left.to_string())])
            });
        }
    }
}

/// What the document declares, as the dialogs list it.
fn declared_list(app: &PdfCraftApp) -> String {
    let declared = app.active_ids().and_then(|(_, id)| app.session.get(id)).map(|d| d.standards()).unwrap_or_default();
    let mut standards: Vec<String> = declared.pdfa.iter().map(|(p, c)| format!("PDF/A-{p}{}", c.to_lowercase())).collect();
    standards.extend(declared.pdfua.map(|p| format!("PDF/UA-{p}")));
    if standards.is_empty() { tl!("none").to_string() } else { standards.join(", ") }
}

/// Standards ▸ PDF/UA. Returns `true` to close.
pub(crate) fn pdfua_body(ui: &mut egui::Ui, app: &mut PdfCraftApp, t: &Tokens) -> bool {
    ui.label(egui::RichText::new("PDF/UA").font(theme::semibold(18.0)));
    ui.add_space(6.0);
    ui.label(crate::i18n::fmt(tl!("Declared conformance: {shown}"), &[("shown", &declared_list(app))]));
    ui.add_space(6.0);
    egui::Grid::new("pdfua-fields").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        ui.label(tl!("Title:"));
        ui.add(egui::TextEdit::singleline(&mut app.pdfua.title).desired_width(320.0));
        ui.end_row();
        ui.label(tl!("Language:"));
        ui.add(egui::TextEdit::singleline(&mut app.pdfua.language).desired_width(120.0).hint_text("en-US"));
        ui.end_row();
    });
    ui.add_space(6.0);
    egui::Frame::new().fill(t.hover).corner_radius(egui::CornerRadius::same(6)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            ui.set_min_height(120.0);
            match &app.pdfua.result {
                None => {
                    ui.label(egui::RichText::new(tl!("Verify to see what the document needs.")).color(t.text_muted));
                }
                Some(result) => {
                    if result.issues.is_empty() {
                        ui.label(crate::i18n::fmt(
                            tl!("PdfCraft's checks found no problems for {level}. This is not a validator result."),
                            &[("level", &format!("PDF/UA-{}", pdfua::PART))],
                        ));
                    }
                    for i in &result.issues {
                        let page = i.finding.page.map(|p| crate::i18n::fmt(tl!(" (page {p})"), &[("p", &(p + 1).to_string())])).unwrap_or_default();
                        let fix = match i.fix {
                            Fix::Auto => String::new(),
                            Fix::Title => tl!("  · fixed when a title is given").to_string(),
                            Fix::Language => tl!("  · fixed when a language is given").to_string(),
                            Fix::Manual => tl!("  · not fixable here").to_string(),
                        };
                        // The checker hands the wording over whole, as the PDF/A list does.
                        ui.label(format!("{}{page}", i.said(&crate::i18n::words)));
                        ui.label(egui::RichText::new(format!("ISO 14289-1 {}{fix}", i.clause)).small().color(t.text_muted));
                    }
                    if !result.manual.is_empty() {
                        ui.add_space(6.0);
                        let names: Vec<String> = result.manual.iter().map(|r| crate::i18n::words(r.name())).collect();
                        ui.label(
                            egui::RichText::new(crate::i18n::fmt(tl!("Still to check by hand: {list}"), &[("list", &names.join(", "))]))
                                .color(t.text_muted),
                        );
                    }
                }
            }
        });
    });
    ui.add_space(10.0);
    let mut close = false;
    let mut action = None;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::pill_button(ui, tl!("Save as PDF/UA"), true).clicked() {
                action = Some(true);
            }
            if widgets::pill_button(ui, tl!("Verify"), false).clicked() {
                action = Some(false);
            }
            if widgets::pill_button(ui, tl!("Close"), false).clicked() {
                close = true;
            }
        });
    });
    match action {
        Some(true) => app.pdfua_convert(),
        Some(false) => app.pdfua_verify(),
        None => {}
    }
    close
}

/// Returns `true` to close.
pub(crate) fn body(ui: &mut egui::Ui, app: &mut PdfCraftApp, t: &Tokens) -> bool {
    ui.label(egui::RichText::new("PDF/A").font(theme::semibold(18.0)));
    ui.add_space(6.0);
    let declared = app.active_ids().and_then(|(_, id)| app.session.get(id)).map(|d| d.standards()).unwrap_or_default();
    let shown = declared_list(app);
    let removal = pdfcraft_engine::Edit::RemoveStandardId { standard: pdfcraft_engine::Standard::PdfA };
    let mut remove = false;
    ui.horizontal(|ui| {
        ui.label(crate::i18n::fmt(tl!("Declared conformance: {shown}"), &[("shown", &shown)]));
        // Worded as Edit ▸ Undo will name it.
        remove = declared.pdfa.is_some() && widgets::pill_button(ui, &crate::i18n::edit_label(&removal.label()), false).clicked();
    });
    if remove && app.apply_edit(removal) {
        app.pdfa.issues = None;
    }
    if !declared.output_intents.is_empty() {
        ui.label(
            egui::RichText::new(crate::i18n::fmt(tl!("Output intent: {list}"), &[("list", &declared.output_intents.join(", "))])).color(t.text_muted),
        );
    }
    ui.add_space(6.0);
    let before = app.pdfa.level;
    ui.horizontal(|ui| {
        ui.label(tl!("Conformance level:"));
        craft_ui::ComboBox::from_id_salt("pdfa-level").selected_text(app.pdfa.level.label()).show_ui(ui, |ui| {
            for l in [Level::A2b, Level::A3b] {
                ui.selectable_value(&mut app.pdfa.level, l, l.label());
            }
        });
    });
    if app.pdfa.level != before {
        app.pdfa.issues = None;
    }
    ui.add_space(6.0);
    egui::Frame::new().fill(t.hover).corner_radius(egui::CornerRadius::same(6)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            ui.set_min_height(120.0);
            match &app.pdfa.issues {
                None => {
                    ui.label(egui::RichText::new(tl!("Verify to see what the document needs.")).color(t.text_muted));
                }
                Some(v) if v.is_empty() => {
                    ui.label(crate::i18n::fmt(
                        tl!("PdfCraft's checks found no problems for {level}. This is not a validator result."),
                        &[("level", app.pdfa.level.label())],
                    ));
                }
                Some(v) => {
                    for i in v {
                        let page = i.page.map(|p| crate::i18n::fmt(tl!(" (page {p})"), &[("p", &(p + 1).to_string())])).unwrap_or_default();
                        let fix = if i.fixable { String::new() } else { tl!("  · not fixable here").to_string() };
                        // The verifier hands the wording over whole, with the document's own name
                        // apart from it, so the problem reads in this language and the name as it is.
                        ui.label(format!("{}{page}", i.said(&crate::i18n::words)));
                        ui.label(egui::RichText::new(format!("ISO 19005 {}{fix}", i.clause)).small().color(t.text_muted));
                    }
                }
            }
        });
    });
    ui.add_space(10.0);
    let mut close = false;
    let mut action = None;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::pill_button(ui, tl!("Save as PDF/A"), true).clicked() {
                action = Some(true);
            }
            if widgets::pill_button(ui, tl!("Verify"), false).clicked() {
                action = Some(false);
            }
            if widgets::pill_button(ui, tl!("Close"), false).clicked() {
                close = true;
            }
        });
    });
    match action {
        Some(true) => app.pdfa_convert(),
        Some(false) => app.pdfa_verify(),
        None => {}
    }
    close
}

#[cfg(test)]
mod wording_tests {
    /// The Standards panel reports what PdfCraft's own checks found; only a run of an external
    /// validator can state the stronger thing, and none is recorded here.
    #[test]
    fn no_standards_panel_wording_claims_conformance() {
        let source = include_str!("standards_ui.rs");
        // Built in pieces so that this file does not match itself.
        for phrase in [concat!("conform", "s to"), concat!("now ", "conforms")] {
            assert!(!source.contains(phrase), "a standards message makes a claim only a validator run can make: {phrase}");
        }
    }
}
