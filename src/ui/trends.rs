//! Progress charts use recorded measurements and bounded, extrema-preserving samples.
use crate::{app::App, theme::Theme};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::Style,
    symbols,
    text::Span,
    widgets::{Axis, Chart, Dataset, GraphType, Paragraph, Wrap},
    Frame,
};

/// Keep extrema and endpoints of time-ordered buckets, bounding chart memory
/// and drawing work by terminal width instead of total session count.
fn sample(points: impl Iterator<Item = (f64, f64)>, count: usize, limit: usize) -> Vec<(f64, f64)> {
    let bucket_size = count.div_ceil((limit / 2).max(1)).max(1);
    let mut result = Vec::with_capacity(count.min(limit + 2));
    let mut min: Option<(f64, f64)> = None;
    let mut max: Option<(f64, f64)> = None;
    let mut last = None;
    for (index, point) in points.enumerate() {
        if index == 0 {
            result.push(point);
        }
        if min.is_none_or(|p| point.1 < p.1) {
            min = Some(point);
        }
        if max.is_none_or(|p| point.1 > p.1) {
            max = Some(point);
        }
        last = Some(point);
        if (index + 1) % bucket_size == 0 {
            push_extrema(&mut result, min.take(), max.take());
        }
    }
    push_extrema(&mut result, min, max);
    if let Some(last) = last {
        if result.last() != Some(&last) {
            result.push(last);
        }
    }
    result
}

fn push_extrema(result: &mut Vec<(f64, f64)>, min: Option<(f64, f64)>, max: Option<(f64, f64)>) {
    if let (Some(min), Some(max)) = (min, max) {
        let pair = if min.0 <= max.0 {
            [min, max]
        } else {
            [max, min]
        };
        for point in pair {
            if result.last() != Some(&point) {
                result.push(point);
            }
        }
    }
}

pub fn draw_trends(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let filtered = app.filtered_sessions();
    if filtered.is_empty() {
        frame.render_widget(
            Paragraph::new("Complete a practice round or broaden the active filters.")
                .block(theme.block("Progress trends"))
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let count = filtered.len();
    let max_x = (count - 1).max(1) as f64;
    let peak = filtered.iter().map(|s| s.wpm).fold(0.0_f64, f64::max);
    let max_y = (peak.max(100.0) * 1.1).max(110.0);
    let limit = (area.width as usize * 2).max(16);
    let wpm = sample(
        filtered.iter().enumerate().map(|(i, s)| (i as f64, s.wpm)),
        count,
        limit,
    );
    let measured = filtered.iter().filter(|s| s.accuracy().is_some()).count();
    let acc = sample(
        filtered
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.accuracy().map(|v| (i as f64, v))),
        measured,
        limit,
    );
    let benchmark = [(0.0, 90.0), (max_x, 90.0)];
    let datasets = vec![
        Dataset::default()
            .name("90% target")
            .marker(symbols::Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(theme.muted))
            .data(&benchmark),
        Dataset::default()
            .name("WPM")
            .marker(symbols::Marker::Braille)
            .graph_type(if count > 1 {
                GraphType::Line
            } else {
                GraphType::Scatter
            })
            .style(Style::default().fg(theme.correct))
            .data(&wpm),
        Dataset::default()
            .name("Accuracy %")
            .marker(symbols::Marker::Braille)
            .graph_type(if measured == count && count > 1 {
                GraphType::Line
            } else {
                GraphType::Scatter
            })
            .style(Style::default().fg(theme.accent))
            .data(&acc),
    ];
    let chunks = Layout::vertical([Constraint::Min(4), Constraint::Length(1)]).split(area);
    let chart = Chart::new(datasets)
        .block(theme.block("Progress trends"))
        .x_axis(
            Axis::default()
                .bounds([0.0, max_x])
                .labels(vec![Span::raw("1"), Span::raw(count.to_string())]),
        )
        .y_axis(Axis::default().bounds([0.0, max_y]).labels(vec![
            Span::raw("0"),
            Span::raw(format!("{:.0}", max_y / 2.0)),
            Span::raw(format!("{max_y:.0}")),
        ]));
    frame.render_widget(chart, chunks[0]);
    let latest = filtered[count - 1];
    frame.render_widget(
        Paragraph::new(format!(
            "Latest {:.1} WPM • Accuracy {} • Measured accuracy {measured}/{count}",
            latest.wpm,
            super::percent(latest.accuracy())
        ))
        .style(Style::default().fg(theme.accent)),
        chunks[1],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sampling_preserves_spikes_and_order() {
        let points = (0..10000).map(|i| (i as f64, if i == 6543 { 900.0 } else { 40.0 }));
        let sampled = sample(points, 10000, 100);
        assert!(sampled.len() <= 102);
        assert!(sampled.contains(&(6543.0, 900.0)));
        assert_eq!(sampled.first().unwrap().0, 0.0);
        assert_eq!(sampled.last().unwrap().0, 9999.0);
        assert!(sampled.windows(2).all(|w| w[0].0 <= w[1].0));
    }
}
