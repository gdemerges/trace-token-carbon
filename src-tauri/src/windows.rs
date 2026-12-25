//! Construction et placement des deux fenêtres.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const POPOVER: &str = "popover";
pub const DASHBOARD: &str = "dashboard";

const POPOVER_W: f64 = 380.0;
/// Hauteur avant que le contenu n'ait dit la sienne.
const POPOVER_H: f64 = 560.0;
const POPOVER_MIN_H: f64 = 160.0;
/// Le popover flotte, il ne se colle ni à la barre ni au bord.
const MARGIN: f64 = 8.0;

pub const DASHBOARD_W: f64 = 1080.0;
pub const DASHBOARD_H: f64 = 760.0;

/// Coin haut-gauche de la fenêtre en mode développement, en points logiques.
pub const DEV_ORIGIN: f64 = 60.0;

/// Le pont `window.trace`, injecté avant tout script de la page.
const BRIDGE: &str = include_str!("bridge.js");

pub fn popover(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(POPOVER)
}

pub fn build_popover(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, POPOVER, WebviewUrl::App("popover/index.html".into()))
        .title("TRACE")
        .inner_size(POPOVER_W, POPOVER_H)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .initialization_script(BRIDGE)
        .build()
}

pub fn show_dashboard(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    // Une fenêtre sans icône dans le Dock est un piège : ni ⌘Tab ni clic ne la
    // ramènent quand elle passe derrière une autre.
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(win) = app.get_webview_window(DASHBOARD) {
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(win);
    }
    let mut builder = WebviewWindowBuilder::new(
        app,
        DASHBOARD,
        WebviewUrl::App("dashboard/index.html".into()),
    )
    .title("TRACE")
    .inner_size(DASHBOARD_W, DASHBOARD_H)
    .min_inner_size(720.0, 520.0)
    .initialization_script(BRIDGE);

    // Une seule barre : celle de la page accueille les feux de la fenêtre.
    #[cfg(target_os = "macos")]
    {
        builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .traffic_light_position(tauri::LogicalPosition::new(16.0, 23.0));
    }

    // En développement, la fenêtre s'ouvre à une position connue. C'est ce qui
    // permet de la photographier seule, sans capturer l'écran entier — donc
    // sans ramener à l'image ce qui n'a rien à y faire.
    if std::env::var_os("TRACE_DEV_SHOW").is_some() {
        builder = builder.position(DEV_ORIGIN, DEV_ORIGIN);
    }
    builder.build()
}

/// Recharge le popover. Il vit caché d'un bout à l'autre de la session, et ne lit
/// la langue et le raccourci qu'à son chargement.
pub fn reload_popover(app: &AppHandle) {
    if let Some(Err(e)) = popover(app).map(|w| w.reload()) {
        log::warn!("rechargement du popover : {e}");
    }
}

/// Ajuste le popover à la hauteur de son contenu, sans sortir de l'écran.
pub fn resize_popover(win: &WebviewWindow, height: f64) {
    if !height.is_finite() {
        return;
    }
    let max = win
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| {
            m.work_area()
                .size
                .to_logical::<f64>(m.scale_factor())
                .height
                - 2.0 * MARGIN
        })
        .unwrap_or(POPOVER_H);
    let height = height.ceil().clamp(POPOVER_MIN_H.min(max), max);
    let _ = win.set_size(tauri::LogicalSize::new(POPOVER_W, height));
    place_popover(win);
}

/// Place le popover contre l'icône de la barre d'état.
///
/// Centré sous elle, ou au-dessus quand la barre est en bas de l'écran —
/// l'usage sous Windows. À défaut d'icône localisable (Linux ne le dit pas),
/// le coin haut-droit de l'écran courant.
pub fn place_popover(win: &WebviewWindow) {
    let icon = win
        .app_handle()
        .tray_by_id(crate::TRAY_ID)
        .and_then(|t| t.rect().ok().flatten())
        .map(|r| {
            // Déjà en pixels physiques : le facteur d'échelle ne sert à rien.
            (
                r.position.to_physical::<f64>(1.0),
                r.size.to_physical::<f64>(1.0),
            )
        })
        .filter(|(_, size)| size.width > 0.0);
    let monitor = icon
        .and_then(|(pos, size)| {
            let x = pos.x + size.width / 2.0;
            let y = pos.y + size.height / 2.0;
            win.available_monitors().ok()?.into_iter().find(|m| {
                let (p, s) = (m.position(), m.size());
                x >= p.x as f64
                    && x < p.x as f64 + s.width as f64
                    && y >= p.y as f64
                    && y < p.y as f64 + s.height as f64
            })
        })
        .or_else(|| win.current_monitor().ok().flatten())
        .or_else(|| win.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else {
        return;
    };

    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let own = win.outer_size().unwrap_or_default();
    let (x, y) = anchor(
        icon.map(|(p, s)| (p.x, p.y, s.width, s.height)),
        (
            area.position.x as f64,
            area.position.y as f64,
            area.size.width as f64,
            area.size.height as f64,
        ),
        (POPOVER_W * scale, own.height as f64),
        MARGIN * scale,
    );
    let _ = win.set_position(tauri::PhysicalPosition::new(x.round(), y.round()));
}

/// Le coin haut-gauche du popover, en pixels physiques. Les rectangles sont
/// (x, y, largeur, hauteur) ; `area` est l'écran moins ses barres.
fn anchor(
    icon: Option<(f64, f64, f64, f64)>,
    area: (f64, f64, f64, f64),
    own: (f64, f64),
    margin: f64,
) -> (f64, f64) {
    let (left, top, width, height) = area;
    let max_x = left + width - own.0 - margin;
    let max_y = (top + height - own.1 - margin).max(top + margin);
    let Some((ix, iy, iw, ih)) = icon else {
        return (max_x, top + margin);
    };
    let x = (ix + iw / 2.0 - own.0 / 2.0).clamp(left + margin, max_x.max(left + margin));
    let below = iy + ih / 2.0 < top + height / 2.0;
    (x, if below { top + margin } else { max_y })
}

#[cfg(test)]
mod tests {
    use super::anchor;

    const SCREEN: (f64, f64, f64, f64) = (0.0, 30.0, 1500.0, 900.0);

    #[test]
    fn centre_sous_l_icone() {
        let at = anchor(Some((700.0, 0.0, 40.0, 30.0)), SCREEN, (380.0, 500.0), 8.0);
        assert_eq!(at, (530.0, 38.0));
    }

    #[test]
    fn reste_dans_l_ecran_au_bord() {
        let at = anchor(Some((1480.0, 0.0, 20.0, 30.0)), SCREEN, (380.0, 500.0), 8.0);
        assert_eq!(at.0, 1112.0);
    }

    #[test]
    fn passe_au_dessus_d_une_barre_en_bas() {
        let at = anchor(
            Some((1400.0, 910.0, 24.0, 24.0)),
            (0.0, 0.0, 1500.0, 900.0),
            (380.0, 500.0),
            8.0,
        );
        assert_eq!(at.1, 392.0);
    }

    #[test]
    fn sans_icone_le_coin_haut_droit() {
        assert_eq!(anchor(None, SCREEN, (380.0, 500.0), 8.0), (1112.0, 38.0));
    }
}
