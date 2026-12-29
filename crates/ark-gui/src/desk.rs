//! Piezas de escritorio: paneles que se arrastran (`drag-strip`), dock que
//! crece bajo el mouse (`magnify`) y globos de ayuda (`tooltip`).

use super::*;
use std::time::Instant;

pub(super) const DOCK_TIMER_ID: usize = 0x4156;
pub(super) const TIP_TIMER_ID: usize = 0x4157;
const DOCK_FRAME_MS: u32 = 16;
const TIP_DELAY_MS: u32 = 350;
/// Tiempo en crecer o volver, en ms.
const DOCK_MS: f32 = 130.0;
/// Lo que siempre queda a la vista de un panel arrastrado.
const GRIP: i32 = 80;
/// Lo que sale un panel de su caja: la sombra.
const PANEL_SPILL: i32 = 96;

/// Un contenedor `magnify` con el mouse cerca. `base` son las cajas y el
/// tamaño de ícono en reposo: el contenedor primero, después lo de adentro.
#[derive(Debug, Clone)]
pub(super) struct Dock {
    id: String,
    base: Vec<(String, [i32; 4], i32)>,
    mouse: f32,
    amount: f32,
    inside: bool,
    tick: Instant,
}

#[derive(Debug, Clone)]
pub(super) struct PanelDrag {
    id: String,
    grab: (i32, i32),
    moved: bool,
}

/// Posición y ancho de cada ítem `(x, ancho, crece)` con el mouse en `mouse`.
/// El conjunto crece parejo hacia los dos lados.
fn spread(items: &[(f32, f32, bool)], mouse: f32, amount: f32, magnify: f32) -> Vec<(f32, f32)> {
    let step = items.windows(2).map(|w| w[1].0 - w[0].0).fold(0.0f32, f32::max).max(1.0);
    let scale = |&(x, w, grows): &(f32, f32, bool)| {
        let far = ((x + w * 0.5 - mouse).abs() / (step * 2.4)).min(1.0);
        let near = (far * std::f32::consts::FRAC_PI_2).cos().powi(2);
        1.0 + if grows { (magnify - 1.0) * near * amount } else { 0.0 }
    };
    let extra: f32 = items.iter().map(|i| i.1 * (scale(i) - 1.0)).sum();
    let mut shift = -extra * 0.5;
    items
        .iter()
        .map(|i| {
            let (x, w) = (i.0 + shift, i.1 * scale(i));
            shift += w - i.1;
            (x, w)
        })
        .collect()
}

impl GuiWindow {
    fn title_h(&self) -> i32 {
        if self.has_custom_title_bar() { CUSTOM_TITLE_BAR_HEIGHT } else { 0 }
    }

    /// Repinta solo `r` (coordenadas del contenido).
    pub(super) fn invalidate_rect(&self, r: RECT) {
        if !self.hwnd.is_null() {
            let top = self.title_h();
            let rc = RECT { top: r.top + top, bottom: r.bottom + top, ..r };
            unsafe { InvalidateRect(self.hwnd, &rc, 0) };
        }
    }

    pub(super) fn invalidate_control(&self, id: &str) {
        if let Some(i) = self.index_of(id) {
            self.invalidate_rect(self.painted_bounds(&self.controls[i]));
        }
    }

    // -- `pointer-events` ----------------------------------------------------

    pub(super) fn inert(&self, c: &Control) -> bool {
        self.resolve(c).ext.inert == Some(true)
    }

    /// El panel visible de más arriba que recibe el mouse en `x,y`. Uno con
    /// `pointer-events: none` solo lo recibe donde tiene controles.
    pub(super) fn panel_at(&self, x: i32, y: i32) -> Option<usize> {
        self.panels.iter().rposition(|p| {
            p.visible
                && p.contains(x, y)
                && (!self.inert(&p.geom)
                    || self.controls.iter().any(|c| {
                        // Un contenedor sin clase no se ve: solo ordena.
                        let seen = c.visible && !(c.arkui_container && c.class.is_none());
                        c.panel.as_deref() == Some(p.id.as_str()) && seen && c.contains(x, y) && !self.inert(c)
                    }))
        })
    }

    // -- Paneles que se arrastran --------------------------------------------

    pub(super) fn panel_area(&self, pos: usize) -> RECT {
        let (x, y, w, h) = self.panels[pos].rect();
        RECT { left: x - PANEL_SPILL, top: y - PANEL_SPILL, right: x + w + PANEL_SPILL, bottom: y + h + PANEL_SPILL }
    }

    /// Lo pasa al frente de los otros paneles arrastrables. Los demás (una
    /// barra, un dock, un diálogo) guardan su lugar.
    pub(super) fn raise_panel(&mut self, id: &str) {
        let Some(pos) = self.panel_index(id).filter(|&i| self.panels[i].drag > 0) else { return };
        let top = self.panels.iter().rposition(|p| p.drag > 0 && p.visible).unwrap_or(pos).max(pos);
        if pos != top {
            let panel = self.panels.remove(pos);
            self.panels.insert(top, panel);
            self.invalidate_rect(self.panel_area(top));
        }
    }

    /// Clic del mouse: activa el panel y, si cayó en su franja, empieza a
    /// moverlo. `true` = el gesto es del panel.
    pub(super) fn panel_down(&mut self, x: i32, y: i32) -> bool {
        let Some(pos) = self.panel_at(x, y).filter(|&i| self.panels[i].drag > 0) else { return false };
        let id = self.panels[pos].id.clone();
        self.raise_panel(&id);
        self.emit(&id, "activate");
        if !self.on_strip(&id, x, y) {
            return false;
        }
        let (px, py, _, _) = self.panels[self.panel_index(&id).unwrap_or(pos)].rect();
        self.panel_drag = Some(PanelDrag { id, grab: (x - px, y - py), moved: false });
        true
    }

    fn on_strip(&self, id: &str, x: i32, y: i32) -> bool {
        self.panel_index(id).is_some_and(|i| y < self.panels[i].rect().1 + self.panels[i].drag)
            && self.hit_blocking(x, y).is_none()
    }

    pub(super) fn panel_double_click(&mut self, x: i32, y: i32) -> bool {
        let Some(pos) = self.panel_at(x, y).filter(|&i| self.panels[i].drag > 0) else { return false };
        let id = self.panels[pos].id.clone();
        let hit = self.on_strip(&id, x, y);
        if hit {
            self.emit(&id, "doubleclick");
        }
        hit
    }

    pub(super) fn panel_drag_to(&mut self, x: i32, y: i32) {
        let Some(drag) = &mut self.panel_drag else { return };
        let (id, grab) = (drag.id.clone(), drag.grab);
        let Some(pos) = self.panels.iter().position(|p| p.id == id) else { return };
        let (ox, oy, w, _) = self.panels[pos].rect();
        // Unos píxeles de tolerancia: un clic tembloroso no mueve nada.
        if !drag.moved && (x - grab.0 - ox).abs().max((y - grab.1 - oy).abs()) < 4 {
            return;
        }
        drag.moved = true;
        let (cw, ch) = self.client_size();
        let grip = GRIP.min(w);
        let nx = (x - grab.0).clamp(grip - w, (cw - grip).max(grip - w));
        let ny = (y - grab.1).clamp(0, (ch - self.panels[pos].drag).max(0));
        if (nx, ny) == (ox, oy) {
            return;
        }
        let before = self.panel_area(pos);
        self.quiet.set(true);
        self.move_panel(&id, Some(nx), Some(ny), None, None);
        self.quiet.set(false);
        self.invalidate_rect(before);
        self.invalidate_rect(self.panel_area(pos));
    }

    pub(super) fn end_panel_drag(&mut self) -> bool {
        let Some(drag) = self.panel_drag.take() else { return false };
        if drag.moved {
            self.emit_panel_move(&drag.id);
        }
        true
    }

    /// `width`/`height` = lugar del panel: lo que recibe el handler.
    fn emit_panel_move(&self, id: &str) {
        let (Some(pos), Some(tx)) = (self.panel_index(id), &self.event_tx) else { return };
        let (x, y, _, _) = self.panels[pos].rect();
        let _ = tx.send(GuiEvent {
            control_id: id.to_string(),
            event: "move",
            min_max: 0,
            width: x,
            height: y,
            x: 0,
            y: 0,
            delta: 0,
            key: 0,
        });
    }

    // -- Dock ----------------------------------------------------------------

    /// Sigue al mouse (`None` = salió de la ventana).
    pub(super) fn dock_mouse(&mut self, at: Option<(i32, i32)>) {
        if !self.skin.rules.iter().any(|r| r.props.magnify.is_some())
            && !self.controls.iter().any(|c| c.style.magnify.is_some())
        {
            return;
        }
        let over = at.and_then(|(x, y)| {
            let c = self.controls.iter().find(|c| {
                c.arkui_container && c.visible && !c.panel_hidden && self.resolve(c).ext.magnify.is_some() && {
                    // Los íconos crecidos asoman por arriba de la caja.
                    let grown = self.docks.iter().any(|d| d.id == c.id);
                    x >= c.x && x < c.x + c.w && y < c.y + c.h && y >= c.y - if grown { c.h / 2 } else { 0 }
                }
            })?;
            let top = self.panel_at(x, y).map(|i| self.panels[i].id.as_str());
            (top.is_none() || top == c.panel.as_deref()).then(|| (c.id.clone(), x as f32))
        });
        let mut woke = false;
        for d in &mut self.docks {
            let inside = over.as_ref().is_some_and(|(id, _)| *id == d.id);
            if d.inside != inside {
                (d.inside, d.tick) = (inside, Instant::now());
                woke = true;
            }
            if let Some((_, x)) = over.as_ref().filter(|_| d.inside) {
                d.mouse = *x;
            }
        }
        if let Some((id, mouse)) = over {
            if !self.docks.iter().any(|d| d.id == id) {
                let base = self.dock_base(&id);
                self.docks.push(Dock { id, base, mouse, amount: 0.0, inside: true, tick: Instant::now() });
                woke = true;
            }
        }
        self.dock_layout();
        // Rearmar el reloj en cada movimiento no lo dejaría sonar nunca.
        if woke {
            self.dock_timer();
        }
    }

    /// El reloj corre solo mientras algo crece o vuelve.
    fn dock_timer(&self) {
        if self.hwnd.is_null() {
            return;
        }
        let moving = self.docks.iter().any(|d| d.amount != if d.inside { 1.0 } else { 0.0 });
        unsafe {
            if moving {
                SetTimer(self.hwnd, DOCK_TIMER_ID, DOCK_FRAME_MS, std::ptr::null_mut());
            } else {
                KillTimer(self.hwnd, DOCK_TIMER_ID);
            }
        }
    }

    fn dock_base(&self, id: &str) -> Vec<(String, [i32; 4], i32)> {
        let Some(i) = self.index_of(id) else { return Vec::new() };
        let dock = &self.controls[i];
        let inside = |c: &&Control| {
            c.panel == dock.panel
                && c.visible
                && c.x >= dock.x
                && c.y >= dock.y
                && c.x + c.w <= dock.x + dock.w
                && c.y + c.h <= dock.y + dock.h
        };
        std::iter::once(dock)
            .chain(self.controls[i + 1..].iter().filter(|c| !c.arkui_container).filter(inside))
            .map(|c| (c.id.clone(), [c.x, c.y, c.w, c.h], c.icon_size))
            .collect()
    }

    pub(super) fn tick_dock(&mut self) {
        let now = Instant::now();
        for d in &mut self.docks {
            let step = (now - d.tick).as_secs_f32() * 1000.0 / DOCK_MS;
            d.tick = now;
            d.amount = (d.amount + if d.inside { step } else { -step }).clamp(0.0, 1.0);
        }
        self.dock_layout();
        self.docks.retain(|d| d.inside || d.amount > 0.0);
        self.dock_timer();
    }

    /// Vuelve los docks a su tamaño antes de que algo cambie el layout.
    pub(super) fn dock_rest(&mut self) {
        for d in std::mem::take(&mut self.docks) {
            for (id, [x, y, w, h], icon) in &d.base {
                if let Some(i) = self.index_of(id) {
                    let c = &mut self.controls[i];
                    (c.x, c.y, c.w, c.h, c.icon_size) = (*x, *y, *w, *h, *icon);
                }
            }
            self.docks.push(d);
        }
    }

    /// Toma las cajas nuevas y vuelve a agrandar lo que estaba agrandado.
    pub(super) fn dock_resume(&mut self) {
        for i in 0..self.docks.len() {
            self.docks[i].base = self.dock_base(&self.docks[i].id.clone());
        }
        self.dock_layout();
    }

    /// Pone cada ítem del dock en su lugar de este cuadro.
    fn dock_layout(&mut self) {
        for d in self.docks.clone() {
            let Some((_, [bx, by, bw, bh], _)) = d.base.first().cloned() else { continue };
            let Some(magnify) = self.index_of(&d.id).and_then(|i| self.resolve(&self.controls[i]).ext.magnify) else {
                continue;
            };
            // Un botón crece; un separador solo se corre; lo demás (el punto
            // de "abierta") sigue al ítem que tiene encima.
            let mut items: Vec<_> = d.base[1..].iter().filter(|(_, b, _)| b[3] * 2 > bh).collect();
            items.sort_by_key(|(_, b, _)| b[0]);
            let button = |id: &str| self.index_of(id).is_some_and(|i| self.controls[i].kind == ControlKind::Button);
            let line: Vec<_> = items.iter().map(|(id, b, _)| (b[0] as f32, b[2] as f32, button(id))).collect();
            // Entra y sale con suavidad.
            let amount = d.amount * d.amount * (3.0 - 2.0 * d.amount);
            let placed = spread(&line, d.mouse, amount, magnify);
            let extra: f32 = placed.iter().zip(&line).map(|(p, l)| p.1 - l.1).sum();
            let mut moved: Vec<(String, [i32; 4], i32)> = Vec::new();
            moved.push((
                d.id.clone(),
                [bx - (extra * 0.5).round() as i32, by, bw + extra.round() as i32, bh],
                d.base[0].2,
            ));
            for (id, b, icon) in &d.base[1..] {
                let center = b[0] as f32 + b[2] as f32 * 0.5;
                let near = |&i: &usize| (line[i].0 + line[i].1 * 0.5 - center).abs();
                let Some(at) = (0..line.len()).min_by(|a, b| near(a).total_cmp(&near(b))) else { continue };
                let (x, w) = placed[at];
                let scale = w / line[at].1.max(1.0);
                let rect = if b[3] * 2 > bh {
                    let (rw, rh) = (w.round() as i32, (b[3] as f32 * scale).round() as i32);
                    [x.round() as i32, b[1] + b[3] - rh, rw, rh]
                } else {
                    let mid = x + w * 0.5 + (center - line[at].0 - line[at].1 * 0.5) * scale;
                    [(mid - b[2] as f32 * 0.5).round() as i32, b[1], b[2], b[3]]
                };
                moved.push((id.clone(), rect, (*icon as f32 * scale).round() as i32));
            }
            let mut changed = false;
            for (id, [x, y, w, h], icon) in moved {
                if let Some(i) = self.index_of(&id) {
                    let c = &mut self.controls[i];
                    changed |= (c.x, c.y, c.w, c.h) != (x, y, w, h);
                    (c.x, c.y, c.w, c.h, c.icon_size) = (x, y, w, h, icon);
                }
            }
            if changed {
                let side = (bw as f32 * 0.5) as i32;
                self.invalidate_rect(RECT { left: bx - side, top: by - bh, right: bx + bw + side, bottom: by + bh + 40 });
            }
        }
    }

    // -- Globos de ayuda -----------------------------------------------------

    /// El mouse pasó a otro control. Si había un globo a la vista, el
    /// siguiente sale sin espera, como en Windows.
    pub(super) fn tip_hover(&mut self, id: Option<&str>) {
        if self.tip.as_ref().map(|t| t.0.as_str()) == id {
            return;
        }
        let recent = self.tip.take().is_some_and(|(old, shown)| {
            self.invalidate_tip(&old);
            shown.is_some()
        });
        let Some(id) = id else { return };
        let has_tip = self.index_of(id).is_some_and(|i| self.resolve(&self.controls[i]).ext.tooltip.is_some());
        if !has_tip {
            return;
        }
        self.tip = Some((id.to_string(), recent.then(Instant::now)));
        if recent {
            self.invalidate_tip(id);
        } else if !self.hwnd.is_null() {
            unsafe { SetTimer(self.hwnd, TIP_TIMER_ID, TIP_DELAY_MS, std::ptr::null_mut()) };
        }
    }

    pub(super) fn show_tip(&mut self) {
        if !self.hwnd.is_null() {
            unsafe { KillTimer(self.hwnd, TIP_TIMER_ID) };
        }
        if let Some((id, shown)) = &mut self.tip {
            shown.get_or_insert_with(Instant::now);
            let id = id.clone();
            self.invalidate_tip(&id);
        }
    }

    fn invalidate_tip(&self, id: &str) {
        if let Some(i) = self.index_of(id) {
            let c = &self.controls[i];
            let text = self.resolve(c).ext.tooltip.unwrap_or_default();
            let side = text.chars().count() as i32 * 6 + 60;
            let mid = c.x + c.w / 2;
            // Contra un borde el globo se corre hacia adentro.
            self.invalidate_rect(RECT { left: mid - side * 2, top: c.y - 60, right: mid + side * 2, bottom: c.y + c.h + 60 });
        }
    }

    pub(super) fn draw_tip(&self, g: &Graphics, cache: &mut RenderCache, w: i32) {
        let Some((id, Some(_))) = &self.tip else { return };
        let Some(c) = self.index_of(id).map(|i| &self.controls[i]).filter(|c| c.visible && !c.panel_hidden) else {
            return;
        };
        let mut st = self.resolve(c);
        let Some(text) = st.ext.tooltip.clone().filter(|t| !t.is_empty()) else { return };
        st.font_size = 13;
        st.font_bold = false;
        let font = get_font(cache, &st.font_family, st.font_size, false);
        if font.is_null() {
            return;
        }
        let (tw, h) = (g.measure_text(&text, font) + 18.0, 28.0);
        let x = (c.x as f32 + (c.w as f32 - tw) * 0.5).min(w as f32 - tw - 6.0).max(6.0);
        let above = c.y as f32 - h - 8.0;
        let y = if above >= 4.0 { above } else { (c.y + c.h) as f32 + 8.0 };
        let (bg, fg) = (st.ext.tooltip_bg.unwrap_or(0xF026_282C), st.ext.tooltip_fg.unwrap_or(0xFFF4_F4F2));
        g.shadow_round_rect(x, y, tw, h, 8.0, 10, 3, 0x3000_0000);
        g.fill_round_rect(x, y, tw, h, 8.0, bg);
        draw_text(g, cache, &text, x, y, tw, h, &st, fg, HAlign::Center, VAlign::Middle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> GuiWindow {
        let mut win = GuiWindow::new("t", 800, 600);
        for (id, x, drag) in [("a", 100, 30), ("b", 150, 30), ("bar", 0, 0)] {
            let mut p = Panel::new(id, x, 100, 300, 200);
            p.visible = true;
            p.drag = drag;
            win.add_panel(p);
        }
        win.move_panel("bar", Some(0), Some(0), Some(800), Some(20));
        win
    }

    #[test]
    fn dragging_raises_the_panel_below_the_fixed_ones() {
        let mut win = window();
        assert!(win.panel_down(110, 110), "la franja de `a`");
        assert_eq!(win.panels.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["b", "a", "bar"]);
        win.panel_drag_to(112, 111);
        assert_eq!(win.panels[1].rect().0, 100, "un temblor no lo mueve");
        win.panel_drag_to(210, 160);
        assert_eq!(win.panels[1].rect(), (200, 150, 300, 200));
        win.panel_drag_to(-5000, -5000);
        assert_eq!(win.panels[1].rect(), (80 - 300, 0, 300, 200), "siempre queda de dónde agarrarlo");
        assert!(win.end_panel_drag());
        assert!(!win.panel_down(-150, 100), "debajo de la franja no se arrastra");
    }

    #[test]
    fn an_inert_panel_only_takes_the_mouse_on_its_controls() {
        let mut win = window();
        win.skin = Skin::parse(".ghost { pointer-events: none; }");
        let mut p = Panel::new("ghost", 0, 0, 800, 600).with_class("ghost");
        p.visible = true;
        win.add_panel(p);
        win.add_control_in(Some("ghost"), Control::new(ControlKind::Button, "ok", "", 700, 500, 50, 20));
        let at = |win: &GuiWindow, x, y| win.panel_at(x, y).map(|i| win.panels[i].id.clone());
        assert_eq!(at(&win, 710, 510).as_deref(), Some("ghost"));
        assert_eq!(at(&win, 200, 200).as_deref(), Some("b"));
        assert_eq!(at(&win, 600, 500), None);
        let mut layout = Control::new(ControlKind::GroupBox, "body", "", 0, 0, 800, 600);
        layout.arkui_container = true;
        win.add_control_in(Some("ghost"), layout);
        assert_eq!(at(&win, 600, 500), None, "un contenedor sin clase no tapa el escritorio");
    }

    #[test]
    fn the_dock_grows_evenly_around_the_mouse() {
        let items: Vec<_> = (0..5).map(|i| (i as f32 * 60.0, 50.0, true)).collect();
        assert_eq!(spread(&items, 145.0, 0.0, 1.5)[4], (240.0, 50.0));
        let out = spread(&items, 145.0, 1.0, 1.5);
        assert!((out[2].1 - 75.0).abs() < 0.01, "bajo el mouse llega al máximo");
        assert!(out[1].1 > out[0].1 && (out[1].1 - out[3].1).abs() < 0.01);
        assert!((out[2].0 + out[2].1 * 0.5 - 145.0).abs() < 0.01, "el del medio no se corre");
        assert!(out.windows(2).all(|w| (w[1].0 - w[0].0 - w[0].1 - 10.0).abs() < 0.01), "mismo espacio entre ítems");
    }
}
