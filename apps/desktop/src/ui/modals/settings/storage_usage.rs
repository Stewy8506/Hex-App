//! Disk-usage bar for the Maintenance › Storage card: HEX data and build
//! caches against the disk's used and free space, plus the largest caches.

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::theme::{HermesTheme, MockupTypeScale, RadiusTokens};
use hex_protocol::models::StorageBreakdownResponse;

/// Shares of the disk, in bar order: HEX data, build caches, other used
/// space, free space. They add up to 1 (all 0 when the total is unknown).
pub(super) fn disk_shares(info: &StorageBreakdownResponse) -> [f32; 4] {
    let total = info
        .disk_total_bytes
        .max(info.total_hex_bytes + info.total_build_cache_bytes + info.disk_free_bytes);
    if total == 0 {
        return [0.0; 4];
    }
    let share = |bytes: u64| bytes as f32 / total as f32;
    let hex = share(info.total_hex_bytes);
    let caches = share(info.total_build_cache_bytes);
    let free = share(info.disk_free_bytes);
    let other = (1.0 - hex - caches - free).max(0.0);
    [hex, caches, other, free]
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub(super) fn render_storage_usage(info: &StorageBreakdownResponse, theme: &HermesTheme) -> Div {
    let [hex, caches, other, free] = disk_shares(info);
    let hex_color: Hsla = theme.accent_blue.into();
    let cache_color: Hsla = theme.warning_amber().into();
    let other_color: Hsla = theme.mockup_border_strong.into();
    // Tiny shares still get a visible sliver.
    let segment = |share: f32, color: Hsla| {
        div()
            .h_full()
            .flex_shrink_0()
            .w(relative(if share > 0.0 { share.max(0.006) } else { 0.0 }))
            .bg(color)
    };
    let bar = div()
        .debug_selector(|| "settings_storage_bar".to_string())
        .w_full()
        .h(px(8.0))
        .flex()
        .rounded_full()
        .overflow_hidden()
        .bg(theme.mockup_canvas)
        .child(segment(hex, hex_color))
        .child(segment(caches, cache_color))
        .child(segment(other, other_color))
        .child(segment(free, theme.transparent().into()));

    let legend_item = |color: Option<Hsla>, label: &'static str, value: String| {
        div()
            .flex()
            .items_center()
            .gap(theme.space(6.0))
            .child(
                div()
                    .size(px(8.0))
                    .rounded_full()
                    .when_some(color, |this, color| this.bg(color))
                    .when(color.is_none(), |this| {
                        this.border_1().border_color(theme.mockup_border_strong)
                    }),
            )
            .child(
                div()
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_muted)
                    .child(label),
            )
            .child(
                div()
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text)
                    .child(value),
            )
    };
    let legend = div()
        .flex()
        .flex_wrap()
        .gap_x(theme.space(16.0))
        .gap_y(theme.space(4.0))
        .child(legend_item(
            Some(hex_color),
            "HEX data",
            info.total_hex_human.clone(),
        ))
        .child(legend_item(
            Some(cache_color),
            "Build caches",
            info.total_build_cache_human.clone(),
        ))
        .child(legend_item(
            Some(other_color),
            "Other",
            human((info.disk_total_bytes as f64 * other as f64) as u64),
        ))
        .child(legend_item(None, "Free", info.disk_free_human.clone()));

    let mut caches_list = div().flex().flex_col().gap(theme.space(4.0));
    for cache in info.build_caches.iter().take(3) {
        caches_list = caches_list.child(
            div()
                .flex()
                .items_center()
                .gap(theme.space(8.0))
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(theme.mockup_text)
                        .child(cache.label.clone()),
                )
                .when(!cache.safe_to_clean, |this| {
                    this.child(
                        div()
                            .px(theme.space(6.0))
                            .rounded(px(RadiusTokens::CHIP))
                            .bg(theme.mockup_pill)
                            .text_color(theme.mockup_text_dim)
                            .child("in use"),
                    )
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(theme.font_mono()[0].clone())
                        .text_color(theme.mockup_text_muted)
                        .child(cache.size_human.clone()),
                ),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(10.0))
        .child(bar)
        .child(legend)
        .when(!info.build_caches.is_empty(), |this| {
            this.child(
                div()
                    .pt(theme.space(2.0))
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("Largest build caches"),
            )
            .child(caches_list)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn disk_shares_add_up_and_order_segments() {
        let info = StorageBreakdownResponse {
            total_hex_bytes: 10,
            total_build_cache_bytes: 30,
            disk_free_bytes: 40,
            disk_total_bytes: 100,
            ..Default::default()
        };
        let shares = disk_shares(&info);
        for (share, expected) in shares.iter().zip([0.1, 0.3, 0.2, 0.4]) {
            assert!((share - expected).abs() < 1e-5, "{shares:?}");
        }
        assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        assert_eq!(disk_shares(&StorageBreakdownResponse::default()), [0.0; 4]);
        assert_eq!(human(1536), "1.5 KB");
    }
}
