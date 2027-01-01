// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the user sees of a delivery without reading its code: the pictures before and after,
//! and the environment to try it in.

use std::path::PathBuf;
use std::sync::Arc;

use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    Context, Div, FontWeight, Hsla, ImageSource, Img, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    RenderImage, StatefulInteractiveElement, Styled, StyledImage, div, img, px,
};

use super::{DeliveriesView, delivery_ref, heading};
use crate::markdown::is_external_link;
use crate::model::{CaptureView, DeliveryDetail, DeliveryView, EnvironmentAddress, EnvironmentView, PictureView};
use crate::theme::{Palette, text};
use crate::ui::{KeyboardStop as _, Pill, call_pill, pill};

/// Under it, the two pictures of a screen stand one above the other.
const FIGURE_MIN_WIDTH: f32 = 260.0;
const PICTURE_MAX_HEIGHT: f32 = 420.0;

fn environment_key(delivery: &DeliveryView) -> String {
    format!("environment:{}", delivery.url)
}

/// The fill of a frame, then the fill and the ink of its label.
type Colors = (Hsla, Hsla, Hsla);

fn before_colors(palette: &Palette) -> Colors {
    (palette.bubble, palette.bubble_hover, palette.foreground)
}

fn after_colors(palette: &Palette) -> Colors {
    (palette.accent_wash, palette.accent, gpui_kit::white())
}

fn drawn(source: impl Into<ImageSource>, fit: ObjectFit) -> Img {
    img(source)
        .w_full()
        // Left out, GPUI gives the picture its own height whatever its width.
        .h_full()
        .max_h(px(PICTURE_MAX_HEIGHT))
        .rounded(px(14.0))
        .object_fit(fit)
}

fn figure(label: String, picture: &PictureView, colors: Colors, palette: &Palette) -> Div {
    // GPUI reads a string as an address, and a path as the file it is.
    let path = PathBuf::from(&picture.path);
    let id = format!("capture:{}", picture.path);
    let shown = drawn(path.clone(), ObjectFit::Contain);
    let opened = div()
        .id(gpui_kit::SharedString::from(id))
        .cursor_pointer()
        .rounded(px(14.0))
        .keyboard_stop(palette)
        .on_click(move |_, _, cx| cx.open_with_system(&path))
        .child(shown);
    framed(label, picture.caption.clone(), colors, opened)
}

/// Both sides of a picture a merge request changes, the one it is not on left out.
pub(super) fn changed_picture(
    before: Option<&Arc<RenderImage>>,
    after: Option<&Arc<RenderImage>>,
    palette: &Palette,
) -> Div {
    let (old, new) = match (before, after) {
        (Some(_), Some(_)) => (tr!("Avant", "Before"), tr!("Après", "After")),
        _ => (tr!("Supprimée", "Removed"), tr!("Ajoutée", "Added")),
    };
    let sides = [
        before.map(|image| (old, image, before_colors(palette))),
        after.map(|image| (new, image, after_colors(palette))),
    ];
    let figures = sides.into_iter().flatten().map(|(label, image, colors)| {
        // An icon stays at its size.
        framed(label, String::new(), colors, drawn(image.clone(), ObjectFit::ScaleDown))
    });
    side_by_side(figures)
}

/// Frames of the same height, whatever the shape of their pictures.
fn side_by_side(figures: impl IntoIterator<Item = Div>) -> Div {
    div().flex().flex_wrap().items_stretch().gap_4().children(figures)
}

fn framed(label: String, caption: String, (fill, tag, color): Colors, picture: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(FIGURE_MIN_WIDTH))
        .gap_3()
        .p_3()
        .rounded(px(22.0))
        .bg(fill)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(text::LABEL)
                .line_height(px(17.0))
                .child(
                    div()
                        .flex_none()
                        .px(px(10.0))
                        .py(px(3.0))
                        .rounded(px(12.0))
                        .bg(tag)
                        .text_color(color)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .child(div().min_w_0().flex_1().child(caption)),
        )
        // The shorter picture stands in the middle of the height of the other.
        .child(div().flex().flex_1().flex_col().justify_center().child(picture))
}

/// The screens the work changes, before and after side by side.
pub(super) fn captures(captures: &[CaptureView], palette: &Palette) -> Option<Div> {
    if captures.is_empty() {
        return None;
    }
    let (before, after) = (before_colors(palette), after_colors(palette));
    let screens = captures.iter().map(|capture| {
        let figures = [
            capture
                .before
                .as_ref()
                .map(|picture| figure(tr!("Avant", "Before"), picture, before, palette)),
            capture
                .after
                .as_ref()
                .map(|picture| figure(tr!("Après", "After"), picture, after, palette)),
        ];
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading(capture.screen.clone()))
            .child(side_by_side(figures.into_iter().flatten()))
    });
    Some(div().flex().flex_col().gap_6().children(screens))
}

impl DeliveriesView {
    /// The buttons that open the environment of a delivery, and stop the one Atlas runs.
    pub(super) fn environment(
        &self,
        delivery: &DeliveryView,
        detail: &DeliveryDetail,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let label = tr!("Ouvrir l'environnement de test", "Open the test environment");
        let row = div().flex().flex_wrap().items_center().gap_2();
        let store = self.store.read(cx);
        match detail.environment.as_ref()? {
            EnvironmentView::Online { url } => is_external_link(url).then(|| {
                let url = url.clone();
                row.child(pill(
                    "open-environment",
                    label,
                    Pill::Quiet,
                    false,
                    palette,
                    move |_, _, cx| cx.open_url(&url),
                ))
            }),
            EnvironmentView::Local => {
                let key = environment_key(delivery);
                let is_starting = store.is_pending(&key) && !delivery.is_environment_open;
                let label = if is_starting {
                    tr!("Démarrage de l'environnement...", "Starting the environment...")
                } else {
                    label
                };
                let failure = store.failure(
                    &key,
                    tr!("L'environnement n'a pas répondu.", "The environment did not answer."),
                );
                let (opened, stopped) = (delivery.clone(), delivery.clone());
                let open = call_pill(
                    &key,
                    label,
                    Pill::Quiet,
                    store,
                    palette,
                    cx.listener(move |this, _, _, cx| this.open_environment(&opened, cx)),
                );
                let stop = delivery.is_environment_open.then(|| {
                    call_pill(
                        &key,
                        tr!("Arrêter l'environnement", "Stop the environment"),
                        Pill::Outline,
                        store,
                        palette,
                        cx.listener(move |this, _, _, cx| this.stop_environment(&stopped, cx)),
                    )
                });
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(row.child(open).children(stop))
                        .children(failure.map(|failure| {
                            div()
                                .text_size(text::BODY)
                                .text_color(palette.blocked_text)
                                .child(failure)
                                .into_any_element()
                        })),
                )
            }
        }
    }

    fn open_environment(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let body = delivery_ref(delivery);
        self.store.update(cx, |store, cx| {
            store.act_then(
                environment_key(delivery),
                cx,
                move |client| client.post_for::<EnvironmentAddress>(routes::DELIVERY_ENVIRONMENT, &body),
                |address, cx| cx.open_url(&address.url),
            );
        });
    }

    fn stop_environment(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let body = delivery_ref(delivery);
        self.store.update(cx, |store, cx| {
            store.act(environment_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_ENVIRONMENT_STOP, Some(&body))
            });
        });
    }
}
