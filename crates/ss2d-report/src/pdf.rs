//! Complete multi-page A4 engineering PDF report generator.
//!
//! Assembles cover banner & metadata/governing-FS cards, two-pass Table of Contents with clickable
//! internal links, numbered engineering sections, vector horizontal FS bar chart, embedded high-DPI
//! cross-section figures, multi-page repeating-header appendices, running headers/footers, and
//! hierarchical PDF `/Outlines` bookmarks with full Unicode Type0 / CIDFontType2 font embedding.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use chrono::Local;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use pdf_writer::types::{ActionType, CidFontType, FontFlags, SystemInfo};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use ss2d_core::{
    support_metrics, GroundwaterMethod, IntersliceFunction, LemMethod, Load, MaterialModel,
    MaterialSpec, Point2, Project, SlipSurfaceDef, SupportKind, SupportType, SurfaceType,
    APP_VERSION, SEISMIC_NOTE,
};
use ss2d_lem::SliceSet;
use ss2d_materials::{clip_friction, EvaluatedMaterial, StrengthContext};
use ss2d_optimizer::{governing_kv_lines, method_notes, AnalysisResults, SearchResult};

use crate::figures::{ensure_report_figures, pattern_bolt_segments, sample_slip_surface};
use crate::fonts::{FontSet, FontStyle, TjItem};
use crate::layout::{
    fs_status, Align, DrawOp, FlowBuilder, HeadingAnchor, LinkRect, PagePlan, Rgb, TableCell,
    TableRow, TableSpec, TextSpan, A4_HEIGHT_PT, A4_WIDTH_PT, BODY_BOTTOM_PT, FRAME_WIDTH_PT,
    MARGIN_LEFT_PT, MARGIN_TOP_PT, PT_PER_MM,
};
use crate::{ReportError, ReportFigures, ReportOptions, Result};

/// Decoded RGB8 image ready for Flate-compressed PDF `/XObject /Subtype /Image` embedding.
struct EmbeddedImage {
    width: u32,
    height: u32,
    compressed_rgb: Vec<u8>,
}

impl EmbeddedImage {
    fn from_png_bytes(png_bytes: &[u8]) -> Result<Self> {
        let dyn_img = image::load_from_memory(png_bytes)
            .map_err(|e| ReportError::Pdf(format!("failed to decode figure PNG: {e}")))?;
        let rgba = dyn_img.to_rgba8();
        let (width, height) = rgba.dimensions();
        if width == 0 || height == 0 {
            return Err(ReportError::Pdf(
                "figure PNG has zero dimensions".to_string(),
            ));
        }
        // Composite over opaque white background for crisp PDF print reproduction.
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for px in rgba.pixels() {
            let a = u16::from(px[3]);
            let inv = 255 - a;
            rgb.push(((u16::from(px[0]) * a + 255 * inv + 127) / 255) as u8);
            rgb.push(((u16::from(px[1]) * a + 255 * inv + 127) / 255) as u8);
            rgb.push(((u16::from(px[2]) * a + 255 * inv + 127) / 255) as u8);
        }
        let compressed_rgb = zlib_compress(&rgb)?;
        Ok(Self {
            width,
            height,
            compressed_rgb,
        })
    }
}

fn zlib_compress(data: &[u8]) -> Result<Vec<u8>> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

/// Normalize empty `ReportOptions` metadata fields from `results.project.summary` and local date.
fn resolve_options(results: &AnalysisResults, options: &ReportOptions) -> ReportOptions {
    let mut opts = options.clone();
    let sum = &results.project.summary;
    if opts.title.trim().is_empty() {
        opts.title = "Slope Stability Analysis Report".to_string();
    }
    if opts.project.trim().is_empty() {
        opts.project = if sum.title.trim().is_empty() {
            "Unnamed Project".to_string()
        } else {
            sum.title.clone()
        };
    }
    if opts.analysis.trim().is_empty() {
        opts.analysis = sum.analysis.clone();
    }
    if opts.author.trim().is_empty() {
        opts.author = sum.author.clone();
    }
    if opts.company.trim().is_empty() {
        opts.company = sum.company.clone();
    }
    if opts.date.trim().is_empty() {
        opts.date = Local::now().format("%Y-%m-%d").to_string();
    }
    opts
}

/// Entry point called by `crate::build_pdf`, writing the complete A4 PDF to `path` and returning
/// the exact generated page count.
pub fn write_report_pdf(
    results: &AnalysisResults,
    path: &Path,
    options: &ReportOptions,
    figures: &ReportFigures,
) -> Result<usize> {
    let mut fonts = FontSet::load()?;
    let opts = resolve_options(results, options);
    let ensured_figs = ensure_report_figures(results, &opts, figures)?;

    let mut images: Vec<EmbeddedImage> = Vec::new();
    let model_img_id = if let Some(bytes) = &ensured_figs.model {
        let id = images.len();
        images.push(EmbeddedImage::from_png_bytes(bytes)?);
        Some(id)
    } else {
        None
    };
    let global_img_id = if let Some(bytes) = &ensured_figs.global_min {
        let id = images.len();
        images.push(EmbeddedImage::from_png_bytes(bytes)?);
        Some(id)
    } else {
        None
    };
    let mut method_img_ids: Vec<(LemMethod, usize)> = Vec::new();
    if opts.method_figures {
        for (&m, res) in &results.results {
            if !(res.lem.ok() && res.fos.is_finite()) {
                continue;
            }
            if let Some(bytes) = ensured_figs.methods.get(m.key()) {
                // Reuse global_img_id when bytes are identical to avoid duplicating XObject streams!
                if let (Some(gid), Some(gbytes)) = (global_img_id, ensured_figs.global_min.as_ref())
                {
                    if bytes == gbytes {
                        method_img_ids.push((m, gid));
                        continue;
                    }
                }
                let id = images.len();
                images.push(EmbeddedImage::from_png_bytes(bytes)?);
                method_img_ids.push((m, id));
            }
        }
    }

    // 1. Build Cover Page (page 0).
    let cover_page = build_cover_page(&fonts, results, &opts, global_img_id, &images);

    // 2. Build Flowing Body Sections & Appendices.
    let mut flow = FlowBuilder::new();
    build_body_sections(
        &mut flow,
        &fonts,
        results,
        &opts,
        model_img_id,
        global_img_id,
        &method_img_ids,
        &images,
    );

    // Strip trailing completely empty body page if nothing was emitted onto it.
    if flow.pages.len() > 1 && flow.pages.last().is_some_and(|p| p.ops.is_empty()) {
        flow.pages.pop();
    }
    let has_body = !flow.pages.first().is_some_and(|p| p.ops.is_empty());

    // 3. Build Optional Two-Pass Table of Contents with exact resolved 1-based page numbers.
    let toc_pages = if opts.toc && !flow.headings.is_empty() {
        build_toc_pages(&fonts, &flow.headings)
    } else {
        Vec::new()
    };
    let body_page_offset = 1 + toc_pages.len();

    let mut all_pages = Vec::with_capacity(1 + toc_pages.len() + flow.pages.len());
    all_pages.push(cover_page);
    all_pages.extend(toc_pages);
    if has_body {
        all_pages.extend(flow.pages);
    }

    // 4. Stamp running headers and `"Page X of Y"` footers across all pages.
    let total_pages = all_pages.len();
    stamp_headers_and_footers(&mut all_pages, &fonts, &opts);

    // 5. Serialize PDF 1.7 document via `pdf-writer`.
    let pdf_bytes = serialize_pdf(
        &all_pages,
        &flow.headings,
        body_page_offset,
        &mut fonts,
        &images,
        &opts,
    )?;

    write_file_atomic(path, &pdf_bytes)?;
    Ok(total_pages)
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    // Write to sibling temporary file then rename (falling back to direct write if cross-device).
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("report.pdf");
    let tmp_path = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    {
        let mut f = fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    if fs::rename(&tmp_path, path).is_err() {
        let res = fs::write(path, bytes);
        let _ = fs::remove_file(&tmp_path);
        res?;
    }
    Ok(())
}

fn build_cover_page(
    fonts: &FontSet,
    results: &AnalysisResults,
    opts: &ReportOptions,
    global_img_id: Option<usize>,
    images: &[EmbeddedImage],
) -> PagePlan {
    let mut page = PagePlan::new(true);
    let x0 = MARGIN_LEFT_PT;
    let mut y = 18.0 * PT_PER_MM;

    // Top Navy Banner with left Accent stripe.
    let title_lines = fonts.wrap_text(FontStyle::Bold, &opts.title, 18.5, FRAME_WIDTH_PT - 28.0);
    let sub_str = if opts.analysis.trim().is_empty() {
        opts.project.clone()
    } else {
        format!("{}  —  {}", opts.project, opts.analysis)
    };
    let sub_lines = fonts.wrap_text(FontStyle::Regular, &sub_str, 11.0, FRAME_WIDTH_PT - 28.0);

    let banner_h =
        34.0 + (title_lines.len() as f64) * 22.5 + (sub_lines.len() as f64) * 14.5 + 14.0;
    page.ops.push(DrawOp::FillRect {
        x: x0,
        y,
        w: FRAME_WIDTH_PT,
        h: banner_h,
        color: Rgb::NAVY,
    });
    page.ops.push(DrawOp::FillRect {
        x: x0,
        y,
        w: 4.5,
        h: banner_h,
        color: Rgb::ACCENT,
    });
    page.ops.push(DrawOp::FillRect {
        x: x0,
        y: y + banner_h - 3.0,
        w: FRAME_WIDTH_PT,
        h: 3.0,
        color: Rgb::ACCENT,
    });

    let brand = format!("SLIPSURFACE2D v{APP_VERSION}   •   2D LIMIT EQUILIBRIUM SLOPE STABILITY");
    page.ops.push(DrawOp::TextLine {
        x: x0 + 16.0,
        baseline_y: y + 20.0,
        text: brand,
        style: FontStyle::SemiBold,
        size_pt: 8.2,
        color: Rgb::new(168, 204, 240),
    });

    let mut ty = y + 28.0;
    let title_asc = fonts.face(FontStyle::Bold).ascent_pt(18.5);
    for line in title_lines {
        page.ops.push(DrawOp::TextLine {
            x: x0 + 16.0,
            baseline_y: ty + title_asc,
            text: line,
            style: FontStyle::Bold,
            size_pt: 18.5,
            color: Rgb::WHITE,
        });
        ty += 22.5;
    }
    ty += 3.0;
    let sub_asc = fonts.face(FontStyle::Regular).ascent_pt(11.0);
    for line in sub_lines {
        page.ops.push(DrawOp::TextLine {
            x: x0 + 16.0,
            baseline_y: ty + sub_asc,
            text: line,
            style: FontStyle::Regular,
            size_pt: 11.0,
            color: Rgb::new(225, 235, 247),
        });
        ty += 14.5;
    }
    y += banner_h + 12.0;

    // Side-by-side Metadata Card (left, 106 mm) & Governing FoS Card (right, 64 mm).
    let left_w = 106.0 * PT_PER_MM;
    let gap_w = 4.0 * PT_PER_MM;
    let right_w = FRAME_WIDTH_PT - left_w - gap_w;

    let dash_if_empty = |s: &str| -> String {
        if s.trim().is_empty() {
            "—".to_string()
        } else {
            s.trim().to_string()
        }
    };
    let meta_rows = [
        ("Project", dash_if_empty(&opts.project)),
        ("Analysis", dash_if_empty(&opts.analysis)),
        ("Company", dash_if_empty(&opts.company)),
        ("Author", dash_if_empty(&opts.author)),
        ("Checked by", dash_if_empty(&opts.checker)),
        ("Report No.", dash_if_empty(&opts.report_no)),
        ("Date", dash_if_empty(&opts.date)),
        (
            "Model file",
            if opts.model_file.trim().is_empty() {
                format!("SlipSurface2D v{APP_VERSION}")
            } else {
                opts.model_file.trim().to_string()
            },
        ),
    ];

    let row_h = 16.8;
    let card_h = (meta_rows.len() as f64) * row_h + 10.0;

    // Metadata card background & rows.
    page.ops.push(DrawOp::FillRect {
        x: x0,
        y,
        w: left_w,
        h: card_h,
        color: Rgb::WHITE,
    });
    for (i, (k, v)) in meta_rows.iter().enumerate() {
        let ry = y + 5.0 + (i as f64) * row_h;
        if i % 2 == 1 {
            page.ops.push(DrawOp::FillRect {
                x: x0 + 0.5,
                y: ry,
                w: left_w - 1.0,
                h: row_h,
                color: Rgb::ZEBRA,
            });
        }
        page.ops.push(DrawOp::TextLine {
            x: x0 + 8.0,
            baseline_y: ry + 11.8,
            text: (*k).to_string(),
            style: FontStyle::SemiBold,
            size_pt: 8.5,
            color: Rgb::MUTED,
        });
        let val_avail = left_w - 82.0;
        let val_line = fonts
            .wrap_text(FontStyle::Regular, v, 8.6, val_avail)
            .into_iter()
            .next()
            .unwrap_or_default();
        page.ops.push(DrawOp::TextLine {
            x: x0 + 76.0,
            baseline_y: ry + 11.8,
            text: val_line,
            style: FontStyle::Regular,
            size_pt: 8.6,
            color: Rgb::INK,
        });
    }
    page.ops.push(DrawOp::StrokeRect {
        x: x0,
        y,
        w: left_w,
        h: card_h,
        color: Rgb::RULE,
        line_width: 0.6,
    });

    // Right Governing FoS Card.
    let rx = x0 + left_w + gap_w;
    page.ops.push(DrawOp::FillRect {
        x: rx,
        y,
        w: right_w,
        h: card_h,
        color: Rgb::ZEBRA,
    });

    let (fos_str, method_str, badge_text, badge_color) =
        if let Some((gm, gres)) = results.global_minimum() {
            let (status_lbl, status_col) = fs_status(gres.fos, opts.target_fs);
            let badge = match opts.target_fs.filter(|&t| t > 0.0 && t.is_finite()) {
                Some(t) => {
                    let upper = if status_lbl == "Inadequate" {
                        "BELOW TARGET"
                    } else {
                        &status_lbl.to_uppercase()
                    };
                    (format!("{upper}  (Target ≥ {t:.2})"), status_col)
                }
                None => ("No target FS defined".to_string(), Rgb::NAVY),
            };
            (
                format!("{:.3}", gres.fos),
                format!("{} ({})", gm.display_name(), results.governing_basis()),
                badge.0,
                badge.1,
            )
        } else {
            (
                "N/A".to_string(),
                "No converged surface".to_string(),
                "NOT CONVERGED".to_string(),
                Rgb::BAD,
            )
        };

    page.ops.push(DrawOp::FillRect {
        x: rx,
        y,
        w: right_w,
        h: 4.0,
        color: badge_color,
    });

    let hdr_lbl = "GOVERNING FACTOR OF SAFETY";
    let hdr_w = fonts.measure_line(FontStyle::SemiBold, hdr_lbl, 8.0);
    page.ops.push(DrawOp::TextLine {
        x: rx + 0.5 * (right_w - hdr_w),
        baseline_y: y + 22.0,
        text: hdr_lbl.to_string(),
        style: FontStyle::SemiBold,
        size_pt: 8.0,
        color: Rgb::MUTED,
    });

    let fos_w = fonts.measure_line(FontStyle::Bold, &fos_str, 30.0);
    page.ops.push(DrawOp::TextLine {
        x: rx + 0.5 * (right_w - fos_w),
        baseline_y: y + 60.0,
        text: fos_str,
        style: FontStyle::Bold,
        size_pt: 30.0,
        color: badge_color,
    });

    // Long method names with their basis must stay inside the card
    let m_size = {
        let w = fonts.measure_line(FontStyle::SemiBold, &method_str, 9.5);
        9.5 * ((right_w - 12.0) / w.max(1.0)).min(1.0)
    };
    let m_w = fonts.measure_line(FontStyle::SemiBold, &method_str, m_size);
    page.ops.push(DrawOp::TextLine {
        x: rx + 0.5 * (right_w - m_w),
        baseline_y: y + 80.0,
        text: method_str,
        style: FontStyle::SemiBold,
        size_pt: m_size,
        color: Rgb::NAVY_DARK,
    });

    // Coloured adequacy pill at bottom of card.
    let pill_h = 22.0;
    let pill_w = right_w - 20.0;
    let pill_x = rx + 10.0;
    let pill_y = y + card_h - pill_h - 12.0;
    page.ops.push(DrawOp::FillRect {
        x: pill_x,
        y: pill_y,
        w: pill_w,
        h: pill_h,
        color: badge_color,
    });
    let bw = fonts.measure_line(FontStyle::Bold, &badge_text, 8.2);
    page.ops.push(DrawOp::TextLine {
        x: pill_x + 0.5 * (pill_w - bw),
        baseline_y: pill_y + 14.2,
        text: badge_text,
        style: FontStyle::Bold,
        size_pt: 8.2,
        color: Rgb::WHITE,
    });

    page.ops.push(DrawOp::StrokeRect {
        x: rx,
        y,
        w: right_w,
        h: card_h,
        color: Rgb::RULE,
        line_width: 0.6,
    });
    y += card_h + 14.0;

    // Optional Cover Preview Figure (`opts.global_figure`).
    if opts.global_figure {
        if let Some(img_id) = global_img_id {
            let img = &images[img_id];
            let non_empty_comments = results
                .project
                .summary
                .comments
                .iter()
                .any(|c| !c.trim().is_empty());
            let reserve_bottom = if non_empty_comments { 96.0 } else { 36.0 };
            let max_h = (BODY_BOTTOM_PT - y - reserve_bottom).clamp(110.0, 275.0);
            let aspect = (img.width as f64) / (img.height as f64);
            let mut dw = FRAME_WIDTH_PT - 4.0;
            let mut dh = dw / aspect;
            if dh > max_h {
                dh = max_h;
                dw = dh * aspect;
            }
            page.ops.push(DrawOp::FillRect {
                x: x0,
                y,
                w: FRAME_WIDTH_PT,
                h: dh + 4.0,
                color: Rgb::WHITE,
            });
            page.ops.push(DrawOp::Image {
                image_id: img_id,
                x: x0 + 0.5 * (FRAME_WIDTH_PT - dw),
                y: y + 2.0,
                w: dw,
                h: dh,
            });
            page.ops.push(DrawOp::StrokeRect {
                x: x0,
                y,
                w: FRAME_WIDTH_PT,
                h: dh + 4.0,
                color: Rgb::RULE,
                line_width: 0.5,
            });
            y += dh + 16.0;
            if let Some((gm, gres)) = results.global_minimum() {
                let cap = format!(
                    "Governing critical slip surface — {} (FS = {:.3})",
                    gm.display_name(),
                    gres.fos
                );
                let cw = fonts.measure_line(FontStyle::Regular, &cap, 8.5);
                page.ops.push(DrawOp::TextLine {
                    x: x0 + 0.5 * (FRAME_WIDTH_PT - cw),
                    baseline_y: y,
                    text: cap,
                    style: FontStyle::Regular,
                    size_pt: 8.5,
                    color: Rgb::MUTED,
                });
                y += 14.0;
            }
        }
    }

    // Optional Project Notes / Comments Box on Cover.
    let comments: Vec<&str> = results
        .project
        .summary
        .comments
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !comments.is_empty() && y + 36.0 < BODY_BOTTOM_PT {
        let joined = comments.join("\n");
        let wrapped = fonts.wrap_text(FontStyle::Regular, &joined, 8.5, FRAME_WIDTH_PT - 20.0);
        let max_lines = (((BODY_BOTTOM_PT - y - 24.0) / 11.5).floor() as usize).max(1);
        let shown: Vec<String> = wrapped.into_iter().take(max_lines).collect();
        let box_h = 20.0 + (shown.len() as f64) * 11.5 + 6.0;
        page.ops.push(DrawOp::FillRect {
            x: x0,
            y,
            w: FRAME_WIDTH_PT,
            h: box_h,
            color: Rgb::ZEBRA,
        });
        page.ops.push(DrawOp::StrokeRect {
            x: x0,
            y,
            w: FRAME_WIDTH_PT,
            h: box_h,
            color: Rgb::RULE,
            line_width: 0.5,
        });
        page.ops.push(DrawOp::TextLine {
            x: x0 + 10.0,
            baseline_y: y + 13.5,
            text: "Project Notes".to_string(),
            style: FontStyle::SemiBold,
            size_pt: 8.5,
            color: Rgb::NAVY,
        });
        let mut cy = y + 26.0;
        for line in shown {
            page.ops.push(DrawOp::TextLine {
                x: x0 + 10.0,
                baseline_y: cy,
                text: line,
                style: FontStyle::Regular,
                size_pt: 8.5,
                color: Rgb::INK,
            });
            cy += 11.5;
        }
    }

    page
}

fn build_toc_pages(fonts: &FontSet, headings: &[HeadingAnchor]) -> Vec<PagePlan> {
    let rows_first_page = 33usize;
    let rows_next_page = 36usize;

    // Pass 1: count exact number of TOC pages required.
    let toc_page_count = if headings.len() <= rows_first_page {
        1
    } else {
        1 + (headings.len() - rows_first_page).div_ceil(rows_next_page)
    };
    let body_offset = 1 + toc_page_count;

    let mut pages = Vec::with_capacity(toc_page_count);
    let mut idx = 0usize;

    for p_i in 0..toc_page_count {
        let mut page = PagePlan::new(false);
        let mut y = MARGIN_TOP_PT;

        if p_i == 0 {
            let title = "Table of Contents";
            let asc = fonts.face(FontStyle::Bold).ascent_pt(15.0);
            page.ops.push(DrawOp::TextLine {
                x: MARGIN_LEFT_PT,
                baseline_y: y + asc,
                text: title.to_string(),
                style: FontStyle::Bold,
                size_pt: 15.0,
                color: Rgb::NAVY,
            });
            y += 20.0;
            page.ops.push(DrawOp::Line {
                x1: MARGIN_LEFT_PT,
                y1: y,
                x2: MARGIN_LEFT_PT + FRAME_WIDTH_PT,
                y2: y,
                color: Rgb::ACCENT,
                line_width: 1.2,
                dash: None,
            });
            y += 12.0;
        }

        let cap = if p_i == 0 {
            rows_first_page
        } else {
            rows_next_page
        };
        let end = (idx + cap).min(headings.len());

        for h in &headings[idx..end] {
            let is_h1 = h.level == 1;
            let indent = if is_h1 { 0.0 } else { 14.0 };
            let style = if is_h1 {
                FontStyle::SemiBold
            } else {
                FontStyle::Regular
            };
            let size = if is_h1 { 9.6 } else { 8.8 };
            let color = if is_h1 { Rgb::NAVY_DARK } else { Rgb::INK };
            let row_h = if is_h1 { 17.5 } else { 15.0 };

            let target_zero_based = body_offset + h.body_page_idx;
            let page_num_str = format!("{}", target_zero_based + 1);
            let num_w = fonts.measure_line(style, &page_num_str, size);

            let raw_lbl = h.display_label();
            let max_lbl_w = FRAME_WIDTH_PT - indent - num_w - 28.0;
            let lbl = fonts
                .wrap_text(style, &raw_lbl, size, max_lbl_w)
                .into_iter()
                .next()
                .unwrap_or(raw_lbl);
            let lbl_w = fonts.measure_line(style, &lbl, size);

            let baseline = y + fonts.face(style).ascent_pt(size) + 2.0;
            page.ops.push(DrawOp::TextLine {
                x: MARGIN_LEFT_PT + indent,
                baseline_y: baseline,
                text: lbl,
                style,
                size_pt: size,
                color,
            });

            // Dotted leader line between heading title and page number.
            let leader_x1 = MARGIN_LEFT_PT + indent + lbl_w + 6.0;
            let leader_x2 = MARGIN_LEFT_PT + FRAME_WIDTH_PT - num_w - 6.0;
            if leader_x2 > leader_x1 + 8.0 {
                page.ops.push(DrawOp::Line {
                    x1: leader_x1,
                    y1: baseline - 2.0,
                    x2: leader_x2,
                    y2: baseline - 2.0,
                    color: Rgb::RULE,
                    line_width: 0.7,
                    dash: Some((1.2, 2.8)),
                });
            }

            page.ops.push(DrawOp::TextLine {
                x: MARGIN_LEFT_PT + FRAME_WIDTH_PT - num_w,
                baseline_y: baseline,
                text: page_num_str,
                style,
                size_pt: size,
                color,
            });

            page.links.push(LinkRect {
                x: MARGIN_LEFT_PT + indent,
                y_top: y,
                w: FRAME_WIDTH_PT - indent,
                h: row_h,
                target_page: target_zero_based,
                target_y_top: h.y_top_pt,
            });

            y += row_h;
        }
        idx = end;
        pages.push(page);
    }

    pages
}

#[allow(clippy::too_many_arguments)]
fn build_body_sections(
    flow: &mut FlowBuilder,
    fonts: &FontSet,
    results: &AnalysisResults,
    opts: &ReportOptions,
    model_img_id: Option<usize>,
    global_img_id: Option<usize>,
    method_img_ids: &[(LemMethod, usize)],
    images: &[EmbeddedImage],
) {
    let project = &results.project;
    let units = &project.general.units;
    let min_keep_h1 = 42.0 * PT_PER_MM;
    let min_keep_h2 = 28.0 * PT_PER_MM;

    let mut sec_no = 0usize;
    let mut table_no = 0usize;
    let mut fig_no = 0usize;

    // ── Section: Executive Summary ──────────────────────────────────────────────────────────
    if opts.results {
        sec_no += 1;
        flow.add_h1(fonts, &sec_no.to_string(), "Executive Summary", min_keep_h1);

        let n_eval = results.results.len() + results.errors.len();
        let mut spans = vec![
            TextSpan::regular("Project "),
            TextSpan::bold(&opts.project),
            TextSpan::regular(format!(
                " was analysed using {n_eval} limit equilibrium method(s). "
            )),
        ];
        if let Some((gm, gres)) = results.global_minimum() {
            let (status_lbl, status_col) = fs_status(gres.fos, opts.target_fs);
            let fs_col = if opts.target_fs.is_some() {
                status_col
            } else {
                Rgb::NAVY
            };
            spans.push(TextSpan::regular(
                "The governing critical factor of safety is ",
            ));
            spans.push(TextSpan::colored_bold(format!("{:.3}", gres.fos), fs_col));
            spans.push(TextSpan::regular(format!(
                " obtained by {}, {} (",
                gm.display_name(),
                results.governing_basis()
            )));
            spans.push(TextSpan::regular(format!(
                "{}). ",
                surface_short_summary(&gres.surface, units.length_unit())
            )));
            if let Some(target) = opts.target_fs.filter(|&t| t > 0.0 && t.is_finite()) {
                spans.push(TextSpan::regular(format!(
                    "Relative to the design target FS = {target:.2}, the slope stability is classified as "
                )));
                spans.push(TextSpan::colored_bold(status_lbl, status_col));
                spans.push(TextSpan::regular(". "));
            }
        } else {
            spans.push(TextSpan::colored_bold(
                "No admissible converged critical slip surface was found.",
                Rgb::BAD,
            ));
            spans.push(TextSpan::regular(" "));
        }
        if results.elapsed_secs > 0.0 || !results.finished_at.is_empty() {
            let timing = match (results.elapsed_secs > 0.0, !results.finished_at.is_empty()) {
                (true, true) => format!(
                    "Computation completed in {:.2} s ({}).",
                    results.elapsed_secs, results.finished_at
                ),
                (true, false) => format!("Computation completed in {:.2} s.", results.elapsed_secs),
                (false, true) => format!("Analysis timestamp: {}.", results.finished_at),
                (false, false) => String::new(),
            };
            spans.push(TextSpan::muted(timing));
        }
        flow.add_rich_paragraph(fonts, &spans, 9.5, 13.5, 6.0);

        // Summary Method FS Table.
        table_no += 1;
        let summary_table = build_critical_fs_table(results, opts, table_no);
        flow.add_table(fonts, &summary_table);

        // Vector Horizontal FS Comparison Bar Chart.
        draw_fs_bar_chart(flow, fonts, results, opts.target_fs);

        // Engineering Cautions & Method Notes.
        let cautions = collect_engineering_cautions(results);
        if !cautions.is_empty() {
            flow.add_paragraph(
                fonts,
                "Engineering Notes & Cautions:",
                FontStyle::SemiBold,
                9.2,
                12.5,
                Rgb::WARN,
                2.0,
            );
            for note in &cautions {
                flow.add_paragraph(
                    fonts,
                    &format!("•  {note}"),
                    FontStyle::Regular,
                    8.8,
                    12.0,
                    Rgb::INK,
                    2.5,
                );
            }
            flow.add_spacer(4.0);
        }
    }

    // ── Section: Slope Model and Geometry ───────────────────────────────────────────────────
    if opts.model {
        sec_no += 1;
        flow.add_h1(
            fonts,
            &sec_no.to_string(),
            "Slope Model and Geometry",
            min_keep_h1,
        );

        let bbox = results.geometry.bounds();
        let ext_span = if bbox.is_valid() {
            format!(
                "x = {:.2} to {:.2} {},  y = {:.2} to {:.2} {}",
                bbox.min_x,
                bbox.max_x,
                units.length_unit(),
                bbox.min_y,
                bbox.max_y,
                units.length_unit()
            )
        } else {
            "—".to_string()
        };
        let total_pattern_bolts: usize = project
            .support_patterns
            .iter()
            .map(|p| pattern_bolt_segments(p, &results.geometry.surface).len())
            .sum();

        let mut pairs = vec![
            (
                "Unit system".to_string(),
                format!(
                    "{}, {}, {}, {}",
                    units.length_unit(), units.line_force_unit(), units.stress_unit(), units.unit_weight_unit()
                ),
            ),
            (
                "Failure direction".to_string(),
                project.general.failure_direction.label().to_string(),
            ),
            ("Domain extents".to_string(), ext_span),
            (
                "Boundaries & regions".to_string(),
                format!(
                    "{} external vertices, {} material boundary polyline(s), {} closed soil/rock region(s)",
                    project.external.len(),
                    project.material_boundaries.len(),
                    results.geometry.regions.len()
                ),
            ),
            (
                "Groundwater definition".to_string(),
                match project.groundwater.method {
                    GroundwaterMethod::WaterTable => {
                        let n_wt = results
                            .geometry
                            .water_table
                            .as_ref()
                            .or(project.water_table.as_ref())
                            .map_or(0, Vec::len);
                        if n_wt >= 2 {
                            format!(
                                "Piezometric water table ({n_wt} vertices, γw = {:.2} {})",
                                project.groundwater.gamma_w, units.unit_weight_unit()
                            )
                        } else {
                            "Water table mode selected (no water-table polyline defined — dry)".to_string()
                        }
                    }
                    GroundwaterMethod::Ru => {
                        format!("Pore-pressure ratio Ru = {:.3}", project.groundwater.ru)
                    }
                    GroundwaterMethod::None => "Dry / No pore-water pressure".to_string(),
                },
            ),
            (
                "Reinforcement & loads".to_string(),
                format!(
                    "{} external load(s), {} individual support(s), {} pattern(s) ({} bolts), {} facing span(s)",
                    project.loads.len(),
                    project.supports.len(),
                    project.support_patterns.len(),
                    total_pattern_bolts,
                    project.facings.len()
                ),
            ),
        ];
        if let Some(tc) = &project.tension_crack {
            if tc.len() >= 2 {
                pairs.push((
                    "Tension crack boundary".to_string(),
                    format!(
                        "{} vertices (water fill = {:.0}%)",
                        tc.len(),
                        project.groundwater.crack_water * 100.0
                    ),
                ));
            }
        }
        for warn in &results.geometry.warnings {
            pairs.push(("Geometry warning".to_string(), warn.clone()));
        }

        table_no += 1;
        flow.add_kv_table(
            fonts,
            Some(format!("Table {table_no} — Model geometry overview")),
            &pairs,
            54.0,
        );

        if let Some(img_id) = model_img_id {
            fig_no += 1;
            let img = &images[img_id];
            flow.add_figure(
                fonts,
                img_id,
                img.width,
                img.height,
                92.0 * PT_PER_MM,
                &format!(
                    "Figure {fig_no} — Slope cross-section model, material zones, groundwater, loads, and supports"
                ),
            );
        }
    }

    // ── Section: Material Properties ────────────────────────────────────────────────────────
    if opts.materials {
        sec_no += 1;
        flow.add_h1(
            fonts,
            &sec_no.to_string(),
            "Material Properties",
            min_keep_h1,
        );

        if project.materials.is_empty() {
            flow.add_paragraph(
                fonts,
                "No materials are defined in this project.",
                FontStyle::Italic,
                9.0,
                12.5,
                Rgb::MUTED,
                6.0,
            );
        } else {
            table_no += 1;
            let mut rows = Vec::with_capacity(project.materials.len());
            for m in &project.materials {
                let gamma_sat_str = if m.use_sat {
                    format!("{:.2}", m.gamma_sat)
                } else {
                    format!("{:.2} (=γ)", m.gamma)
                };
                let mut water_parts = Vec::new();
                if m.model.is_total_stress() && m.model != MaterialModel::Shansep {
                    water_parts.push("Total stress".to_string());
                } else if !m.use_water {
                    water_parts.push("Dry".to_string());
                } else {
                    water_parts.push(format!("Hu={:.2}", m.hu));
                }
                if m.bbar > 0.0 {
                    water_parts.push(format!("B̄={:.2}", m.bbar));
                }
                if m.excess_load {
                    water_parts.push("excess-load".to_string());
                }
                rows.push(TableRow::new(vec![
                    TableCell::swatch(Rgb::from_hex(&m.color)),
                    TableCell::styled(m.name.clone(), FontStyle::SemiBold, Rgb::INK),
                    TableCell::plain(m.model.display_name()),
                    TableCell::plain(m.parameter_text()),
                    TableCell::plain(format!("{:.2}", m.gamma)),
                    TableCell::plain(gamma_sat_str),
                    TableCell::plain(water_parts.join(", ")),
                ]));
            }
            let mat_spec = TableSpec::standard(
                Some(format!(
                    "Table {table_no} — Soil and rock material properties ({} / {})",
                    units.unit_weight_unit(),
                    units.stress_unit()
                )),
                vec![
                    "Col.".to_string(),
                    "Material".to_string(),
                    "Constitutive Model".to_string(),
                    "Strength Parameters".to_string(),
                    format!("γ [{}]", units.unit_weight_unit()),
                    format!("γsat [{}]", units.unit_weight_unit()),
                    "Pore Water".to_string(),
                ],
                &[10.0, 28.0, 34.0, 48.0, 16.0, 18.0, 20.0],
                vec![
                    Align::Center,
                    Align::Left,
                    Align::Left,
                    Align::Left,
                    Align::Right,
                    Align::Right,
                    Align::Left,
                ],
                rows,
            );
            flow.add_table(fonts, &mat_spec);

            // Emit model equations & constitutive notes for any non-MC models used.
            let mut seen_models = HashSet::new();
            for m in &project.materials {
                if m.model != MaterialModel::MohrCoulomb && seen_models.insert(m.model) {
                    let note = m.model.note();
                    let txt = if note.is_empty() {
                        format!(
                            "•  {} ({}): {}",
                            m.model.display_name(),
                            m.model.key(),
                            m.model.formula()
                        )
                    } else {
                        format!(
                            "•  {} ({}): {} — {}",
                            m.model.display_name(),
                            m.model.key(),
                            m.model.formula(),
                            note
                        )
                    };
                    flow.add_paragraph(fonts, &txt, FontStyle::Regular, 8.3, 11.2, Rgb::MUTED, 2.0);
                }
            }
            flow.add_spacer(4.0);
        }
    }

    // ── Section: Analysis Settings ──────────────────────────────────────────────────────────
    if opts.settings {
        sec_no += 1;
        flow.add_h1(fonts, &sec_no.to_string(), "Analysis Settings", min_keep_h1);

        let selected_methods = if project.methods.methods.is_empty() {
            "—".to_string()
        } else {
            project
                .methods
                .methods
                .iter()
                .map(|m| m.display_name())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let interslice_desc = if project.methods.interslice == IntersliceFunction::ClippedSine {
            format!(
                "{} (f_start = {:.2}, f_end = {:.2})",
                project.methods.interslice.display_name(),
                project.methods.f_start,
                project.methods.f_end
            )
        } else {
            project.methods.interslice.display_name().to_string()
        };

        let (pop, max_gen) = project.surfaces.effort.pop_and_iter();
        let surf_desc = match project.surfaces.surface_type {
            SurfaceType::Circular => {
                if let Some(fc) = &project.surfaces.user_circle {
                    format!(
                        "Circular — Fixed circle (Xc = {:.3}, Yc = {:.3}, R = {:.3} {})",
                        fc.xc, fc.yc, fc.r, units.length_unit()
                    )
                } else {
                    format!(
                        "Circular search (effort = '{}' [pop={}, iter={}], seed = {})",
                        project.surfaces.effort.key(),
                        pop,
                        max_gen,
                        project.surfaces.seed
                    )
                }
            }
            SurfaceType::Noncircular => format!(
                "Non-circular ({}, n_ctrl = {}, convex_only = {}, effort = '{}' [pop={}, iter={}], seed = {})",
                project.surfaces.noncircular_shape.key(),
                project.surfaces.n_ctrl,
                project.surfaces.convex_only,
                project.surfaces.effort.key(),
                pop,
                max_gen,
                project.surfaces.seed
            ),
            SurfaceType::User => {
                if let Some(fc) = &project.surfaces.user_circle {
                    format!(
                        "User-defined fixed circle (Xc = {:.3}, Yc = {:.3}, R = {:.3} {})",
                        fc.xc, fc.yc, fc.r, units.length_unit()
                    )
                } else {
                    let n_pts = project.surfaces.user_surface.as_ref().map_or(0, Vec::len);
                    format!("User-defined polyline slip surface ({n_pts} vertices)")
                }
            }
        };

        let limits_desc = match (project.surfaces.left_range, project.surfaces.right_range) {
            (Some([l0, l1]), Some([r0, r1])) => format!(
                "Left: [{:.2}, {:.2}] {},  Right: [{:.2}, {:.2}] {}",
                l0,
                l1,
                units.length_unit(),
                r0,
                r1,
                units.length_unit()
            ),
            (Some([l0, l1]), None) => {
                format!("Left: [{:.2}, {:.2}] {}", l0, l1, units.length_unit())
            }
            (None, Some([r0, r1])) => {
                format!("Right: [{:.2}, {:.2}] {}", r0, r1, units.length_unit())
            }
            (None, None) => "Full ground surface domain (unrestricted)".to_string(),
        };

        let mut settings_pairs = vec![
            ("Selected LEM methods".to_string(), selected_methods),
            (
                "Discretization & solver".to_string(),
                format!(
                    "{} vertical slices, tolerance = {:.5}, max iterations = {}",
                    project.methods.n_slices, project.methods.tolerance, project.methods.max_iter
                ),
            ),
            ("GLE interslice function".to_string(), interslice_desc),
            (
                "Physical admissibility".to_string(),
                format!(
                    "check = {}, min depth = {:.2} {}, m_α,min = {:.2}, max E ratio = {:.1}",
                    project.advanced.check_admissibility,
                    project.advanced.min_depth,
                    units.length_unit(),
                    project.advanced.m_alpha_min,
                    project.advanced.e_max_ratio
                ),
            ),
            (
                "Groundwater & crack water".to_string(),
                format!(
                    "mode = '{}', γw = {:.2} {}, Ru = {:.3}, crack water fill = {:.0}%",
                    project.groundwater.method.key(),
                    project.groundwater.gamma_w,
                    units.unit_weight_unit(),
                    project.groundwater.ru,
                    project.groundwater.crack_water * 100.0
                ),
            ),
            (
                "Pseudo-static seismic".to_string(),
                project.seismic.clause(),
            ),
            ("Surface search".to_string(), surf_desc),
            ("Entry / exit x limits".to_string(), limits_desc),
            (
                "Report data output level".to_string(),
                project.general.data_output.clone(),
            ),
        ];

        for kv_line in governing_kv_lines(project, &results.results) {
            settings_pairs.push(("Governing vertical kv".to_string(), kv_line));
        }

        table_no += 1;
        flow.add_kv_table(
            fonts,
            Some(format!(
                "Table {table_no} — Limit equilibrium and search settings"
            )),
            &settings_pairs,
            54.0,
        );

        if project.seismic.kh != 0.0 || project.seismic.kv != 0.0 {
            flow.add_paragraph(
                fonts,
                SEISMIC_NOTE,
                FontStyle::Italic,
                8.2,
                11.0,
                Rgb::MUTED,
                5.0,
            );
        }
    }

    // ── Section: External Loads, Supports & Facings ─────────────────────────────────────────
    if opts.loads {
        sec_no += 1;
        flow.add_h1(
            fonts,
            &sec_no.to_string(),
            "External Loads, Supports and Facings",
            min_keep_h1,
        );

        let has_any = !project.loads.is_empty()
            || !project.supports.is_empty()
            || !project.support_patterns.is_empty()
            || !project.facings.is_empty();

        if !has_any {
            flow.add_paragraph(
                fonts,
                "No external surface loads, reinforcement elements, support patterns, or shotcrete facings are applied in this analysis.",
                FontStyle::Regular,
                9.2,
                13.0,
                Rgb::MUTED,
                6.0,
            );
        } else {
            let mut sub_no = 0usize;

            // 1. External Loads
            if !project.loads.is_empty() {
                sub_no += 1;
                flow.add_h2(
                    fonts,
                    &format!("{sec_no}.{sub_no}"),
                    "External Surface Loads",
                    min_keep_h2,
                );
                table_no += 1;
                let mut rows = Vec::with_capacity(project.loads.len());
                for (i, ld) in project.loads.iter().enumerate() {
                    match ld {
                        Load::Distributed {
                            points,
                            q,
                            orientation,
                            ..
                        } => {
                            // Sort x1 <= x2 and swap q1/q2 accordingly.
                            let (x1, q1, x2, q2) = if points[0].x <= points[1].x {
                                (points[0].x, q[0], points[1].x, q[1])
                            } else {
                                (points[1].x, q[1], points[0].x, q[0])
                            };
                            let mag = if (q1 - q2).abs() < 1e-9 {
                                format!("{q1:.2} {}", units.stress_unit())
                            } else {
                                format!("{q1:.2} – {q2:.2} {}", units.stress_unit())
                            };
                            rows.push(TableRow::new(vec![
                                TableCell::plain((i + 1).to_string()),
                                TableCell::plain("Distributed"),
                                TableCell::plain(format!(
                                    "x = {x1:.2} – {x2:.2} {}",
                                    units.length_unit()
                                )),
                                TableCell::plain(mag),
                                TableCell::plain(orientation.key()),
                            ]));
                        }
                        Load::Line {
                            point,
                            magnitude,
                            angle,
                            ..
                        } => {
                            rows.push(TableRow::new(vec![
                                TableCell::plain((i + 1).to_string()),
                                TableCell::plain("Line / Point"),
                                TableCell::plain(format!(
                                    "({:.2}, {:.2}) {}",
                                    point.x,
                                    point.y,
                                    units.length_unit()
                                )),
                                TableCell::plain(format!(
                                    "{magnitude:.2} {}",
                                    units.line_force_unit()
                                )),
                                TableCell::plain(format!("{angle:.1}° CCW")),
                            ]));
                        }
                    }
                }
                let load_spec = TableSpec::standard(
                    Some(format!("Table {table_no} — External surface loads")),
                    vec![
                        "#".to_string(),
                        "Load Type".to_string(),
                        "Location".to_string(),
                        "Magnitude".to_string(),
                        "Direction".to_string(),
                    ],
                    &[12.0, 32.0, 54.0, 44.0, 32.0],
                    vec![
                        Align::Right,
                        Align::Left,
                        Align::Left,
                        Align::Right,
                        Align::Left,
                    ],
                    rows,
                );
                flow.add_table(fonts, &load_spec);
            }

            // 2. Support Properties, Individual Placements & Bolt Patterns
            if !project.supports.is_empty() || !project.support_patterns.is_empty() {
                sub_no += 1;
                flow.add_h2(
                    fonts,
                    &format!("{sec_no}.{sub_no}"),
                    "Reinforcement Supports and Patterns",
                    min_keep_h2,
                );

                let used_names: HashSet<&str> = project
                    .supports
                    .iter()
                    .map(|s| s.support_type.as_str())
                    .chain(
                        project
                            .support_patterns
                            .iter()
                            .map(|p| p.support_type.as_str()),
                    )
                    .collect();

                let used_types: Vec<&SupportType> = project
                    .support_types
                    .iter()
                    .filter(|st| used_names.contains(st.name.as_str()))
                    .collect();

                if !used_types.is_empty() {
                    table_no += 1;
                    let rows = used_types
                        .iter()
                        .map(|st| {
                            TableRow::new(vec![
                                TableCell::swatch(Rgb::from_hex(&st.color)),
                                TableCell::styled(st.name.clone(), FontStyle::SemiBold, Rgb::INK),
                                TableCell::plain(st.kind.display_name()),
                                TableCell::plain(format!(
                                    "{} / {}",
                                    st.application.key(),
                                    st.orientation.key()
                                )),
                                TableCell::plain(format_support_type_params(st, units)),
                            ])
                        })
                        .collect();
                    let st_spec = TableSpec::standard(
                        Some(format!(
                            "Table {table_no} — Reinforcement support type properties"
                        )),
                        vec![
                            "Col.".to_string(),
                            "Name".to_string(),
                            "Kind".to_string(),
                            "Mode / Orient.".to_string(),
                            "Capacity Parameters".to_string(),
                        ],
                        &[10.0, 28.0, 28.0, 30.0, 78.0],
                        vec![
                            Align::Center,
                            Align::Left,
                            Align::Left,
                            Align::Left,
                            Align::Left,
                        ],
                        rows,
                    );
                    flow.add_table(fonts, &st_spec);
                }

                if !project.supports.is_empty() {
                    table_no += 1;
                    let rows = project
                        .supports
                        .iter()
                        .enumerate()
                        .map(|(i, sp)| {
                            let (len, ang, _) = support_metrics(sp.a, sp.b);
                            TableRow::new(vec![
                                TableCell::plain((i + 1).to_string()),
                                TableCell::plain(sp.support_type.clone()),
                                TableCell::plain(format!("({:.2}, {:.2})", sp.a.x, sp.a.y)),
                                TableCell::plain(format!("({:.2}, {:.2})", sp.b.x, sp.b.y)),
                                TableCell::plain(format!("{len:.2}")),
                                TableCell::plain(format!("{ang:.1}°")),
                            ])
                        })
                        .collect();
                    let sp_spec = TableSpec::standard(
                        Some(format!("Table {table_no} — Individual support elements")),
                        vec![
                            "#".to_string(),
                            "Support Type".to_string(),
                            format!("Head A [{}]", units.length_unit()),
                            format!("End B [{}]", units.length_unit()),
                            format!("Length [{}]", units.length_unit()),
                            "Inclination".to_string(),
                        ],
                        &[12.0, 42.0, 34.0, 34.0, 26.0, 26.0],
                        vec![
                            Align::Right,
                            Align::Left,
                            Align::Right,
                            Align::Right,
                            Align::Right,
                            Align::Right,
                        ],
                        rows,
                    );
                    flow.add_table(fonts, &sp_spec);
                }

                if !project.support_patterns.is_empty() {
                    table_no += 1;
                    let rows = project
                        .support_patterns
                        .iter()
                        .enumerate()
                        .map(|(i, pt)| {
                            let n_bolts =
                                pattern_bolt_segments(pt, &results.geometry.surface).len();
                            TableRow::new(vec![
                                TableCell::plain((i + 1).to_string()),
                                TableCell::plain(pt.support_type.clone()),
                                TableCell::plain(format!(
                                    "({:.2}, {:.2}) → ({:.2}, {:.2})",
                                    pt.p1.x, pt.p1.y, pt.p2.x, pt.p2.y
                                )),
                                TableCell::plain(format!("{:.2}", pt.spacing)),
                                TableCell::plain(format!("{:.2}", pt.length)),
                                TableCell::plain(format!("{:.1}°", pt.angle)),
                                TableCell::plain(format!("{:.2}", pt.offset)),
                                TableCell::plain(n_bolts.to_string()),
                            ])
                        })
                        .collect();
                    let pt_spec = TableSpec::standard(
                        Some(format!("Table {table_no} — Support patterns")),
                        vec![
                            "#".to_string(),
                            "Support Type".to_string(),
                            "Surface Span".to_string(),
                            "Spacing".to_string(),
                            "Length".to_string(),
                            "Angle".to_string(),
                            "Offset".to_string(),
                            "Bolts".to_string(),
                        ],
                        &[10.0, 32.0, 50.0, 18.0, 18.0, 16.0, 16.0, 14.0],
                        vec![
                            Align::Right,
                            Align::Left,
                            Align::Left,
                            Align::Right,
                            Align::Right,
                            Align::Right,
                            Align::Right,
                            Align::Right,
                        ],
                        rows,
                    );
                    flow.add_table(fonts, &pt_spec);
                }
            }

            // 3. Shotcrete + Wire-Mesh Facings
            if !project.facings.is_empty() {
                sub_no += 1;
                flow.add_h2(
                    fonts,
                    &format!("{sec_no}.{sub_no}"),
                    "Slope Surface Facings",
                    min_keep_h2,
                );
                table_no += 1;
                let rows = project
                    .facings
                    .iter()
                    .enumerate()
                    .map(|(i, fc)| {
                        let x_lo = fc.x1.min(fc.x2);
                        let x_hi = fc.x1.max(fc.x2);
                        let props = if let Some(ft) = project.facing_type(&fc.facing_type) {
                            format!(
                                "t={:.2} {}, τ={:.0} {}, mesh {} (As={:.0} mm²/m, fy={:.0} MPa), V_cap={:.1} {}, {}",
                                ft.thickness,
                                units.length_unit(),
                                ft.tau,
                                units.stress_unit(),
                                ft.mesh,
                                ft.mesh_as,
                                ft.mesh_fy,
                                ft.capacity(),
                                units.line_force_unit(),
                                ft.application.key()
                            )
                        } else {
                            "—".to_string()
                        };
                        TableRow::new(vec![
                            TableCell::plain((i + 1).to_string()),
                            TableCell::styled(fc.facing_type.clone(), FontStyle::SemiBold, Rgb::INK),
                            TableCell::plain(format!("{x_lo:.2} – {x_hi:.2} {}", units.length_unit())),
                            TableCell::plain(props),
                        ])
                    })
                    .collect();
                let fac_spec = TableSpec::standard(
                    Some(format!(
                        "Table {table_no} — Shotcrete and welded wire-mesh facings"
                    )),
                    vec![
                        "#".to_string(),
                        "Facing Type".to_string(),
                        "Horizontal Span".to_string(),
                        "Properties & Shear Capacity".to_string(),
                    ],
                    &[10.0, 30.0, 34.0, 100.0],
                    vec![Align::Right, Align::Left, Align::Left, Align::Left],
                    rows,
                );
                flow.add_table(fonts, &fac_spec);
            }
        }
    }

    // ── Section: Detailed Stability Analysis Results ────────────────────────────────────────
    if opts.results {
        sec_no += 1;
        flow.add_h1(
            fonts,
            &sec_no.to_string(),
            "Stability Analysis Results",
            min_keep_h1,
        );

        // Convergence & Equilibrium Residuals Table.
        table_no += 1;
        let conv_table = build_convergence_table(results, table_no);
        flow.add_table(fonts, &conv_table);

        // Global Minimum Figure.
        let global_method = results.global_minimum().map(|(m, _)| m);
        if opts.global_figure {
            if let (Some((gm, gres)), Some(img_id)) = (results.global_minimum(), global_img_id) {
                fig_no += 1;
                let img = &images[img_id];
                let (exit_x, entry_x) = exit_entry_x(&gres.slices);
                flow.add_figure(
                    fonts,
                    img_id,
                    img.width,
                    img.height,
                    96.0 * PT_PER_MM,
                    &format!(
                        "Figure {fig_no} — Governing critical slip surface ({}, FS = {:.3}, {}, exit x = {:.2} {}, entry x = {:.2} {})",
                        gm.display_name(),
                        gres.fos,
                        surface_short_summary(&gres.surface, units.length_unit()),
                        exit_x,
                        units.length_unit(),
                        entry_x,
                        units.length_unit()
                    ),
                );
            }
        }

        // Per-Method Cross-Section Figures.
        if opts.method_figures && !method_img_ids.is_empty() {
            let show_each = method_img_ids.len() > 1 || !opts.global_figure;
            if show_each {
                flow.add_h2(
                    fonts,
                    &format!("{sec_no}.1"),
                    "Critical Slip Surfaces by Method",
                    min_keep_h2,
                );
                for &(m, img_id) in method_img_ids {
                    if opts.global_figure && method_img_ids.len() == 1 && Some(m) == global_method {
                        continue;
                    }
                    if let Some(res) = results.results.get(&m) {
                        fig_no += 1;
                        let img = &images[img_id];
                        let (exit_x, entry_x) = exit_entry_x(&res.slices);
                        flow.add_figure(
                            fonts,
                            img_id,
                            img.width,
                            img.height,
                            88.0 * PT_PER_MM,
                            &format!(
                                "Figure {fig_no} — {} critical surface (FS = {:.3}, {}, exit x = {:.2} {}, entry x = {:.2} {})",
                                m.display_name(),
                                res.fos,
                                surface_short_summary(&res.surface, units.length_unit()),
                                exit_x,
                                units.length_unit(),
                                entry_x,
                                units.length_unit()
                            ),
                        );
                    }
                }
            }
        }

        // Mobilised Support & Facing Forces Table (`opts.support_forces`).
        if opts.support_forces {
            let max_output = project.general.data_output.eq_ignore_ascii_case("maximum");
            let methods_with_forces: Vec<(LemMethod, &SearchResult)> = if max_output {
                results
                    .results
                    .iter()
                    .filter(|(_, r)| r.lem.ok() && !r.slices.support_forces.is_empty())
                    .map(|(&m, r)| (m, r))
                    .collect()
            } else {
                results
                    .global_minimum()
                    .filter(|(_, r)| !r.slices.support_forces.is_empty())
                    .into_iter()
                    .collect()
            };

            if !methods_with_forces.is_empty() {
                flow.add_h2(
                    fonts,
                    "",
                    "Mobilised Reinforcement and Facing Forces",
                    min_keep_h2,
                );
                for (m, res) in methods_with_forces {
                    table_no += 1;
                    let rows = res
                        .slices
                        .support_forces
                        .iter()
                        .enumerate()
                        .map(|(i, sf)| {
                            let t_mob = sf.mobilized(res.fos).unwrap_or(sf.t_cap);
                            let app = if sf.passive {
                                "Passive (T/FS)"
                            } else {
                                "Active"
                            };
                            TableRow::new(vec![
                                TableCell::plain((i + 1).to_string()),
                                TableCell::styled(
                                    if sf.label.is_empty() {
                                        format!("Support {}", sf.index + 1)
                                    } else {
                                        sf.label.clone()
                                    },
                                    FontStyle::SemiBold,
                                    Rgb::INK,
                                ),
                                TableCell::plain(format!("({:.2}, {:.2})", sf.x, sf.y)),
                                TableCell::plain(app),
                                TableCell::plain(format!("{:.2}", sf.l_in)),
                                TableCell::plain(format!("{:.2}", sf.l_out)),
                                TableCell::plain(format!("{:.2}", sf.t_cap)),
                                TableCell::plain(format!("{t_mob:.2}")),
                                TableCell::plain(sf.governing.clone()),
                            ])
                        })
                        .collect();
                    let sf_spec = TableSpec::standard(
                        Some(format!(
                            "Table {table_no} — Mobilised support and facing forces on critical surface ({}, FS = {:.3})",
                            m.display_name(),
                            res.fos
                        )),
                        vec![
                            "#".to_string(),
                            "Element".to_string(),
                            format!("Crossing [{}]", units.length_unit()),
                            "Application".to_string(),
                            format!("L_in [{}]", units.length_unit()),
                            format!("L_out [{}]", units.length_unit()),
                            format!("T_cap [{}]", units.line_force_unit()),
                            format!("T_mob [{}]", units.line_force_unit()),
                            "Governing".to_string(),
                        ],
                        &[8.0, 28.0, 26.0, 22.0, 15.0, 15.0, 19.0, 19.0, 22.0],
                        vec![
                            Align::Right,
                            Align::Left,
                            Align::Right,
                            Align::Left,
                            Align::Right,
                            Align::Right,
                            Align::Right,
                            Align::Right,
                            Align::Left,
                        ],
                        rows,
                    );
                    flow.add_table(fonts, &sf_spec);
                }
            }
        }

        // Tension Crack Intersections on Critical Surfaces.
        let crack_rows: Vec<TableRow> = results
            .results
            .iter()
            .filter_map(|(m, r)| {
                let hit = r.slices.crack.as_ref()?;
                Some(TableRow::new(vec![
                    TableCell::styled(m.display_name(), FontStyle::SemiBold, Rgb::INK),
                    TableCell::plain(format!("{:.3}", hit.x)),
                    TableCell::plain(format!("{:.3}", hit.y_ground)),
                    TableCell::plain(format!("{:.3}", hit.y_bottom)),
                    TableCell::plain(format!("{:.3}", hit.depth)),
                    TableCell::plain(format!("{:.3}", hit.hw)),
                    TableCell::plain(format!("{:.2}", hit.pw)),
                ]))
            })
            .collect();
        if !crack_rows.is_empty() {
            table_no += 1;
            let tc_spec = TableSpec::standard(
                Some(format!(
                    "Table {table_no} — Active tension crack intersections and hydrostatic water thrust"
                )),
                vec![
                    "Method".to_string(),
                    format!("x [{}]", units.length_unit()),
                    format!("y_ground [{}]", units.length_unit()),
                    format!("y_base [{}]", units.length_unit()),
                    format!("Depth [{}]", units.length_unit()),
                    format!("h_w [{}]", units.length_unit()),
                    format!("P_w [{}]", units.line_force_unit()),
                ],
                &[42.0, 20.0, 23.0, 23.0, 22.0, 22.0, 22.0],
                vec![
                    Align::Left,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                    Align::Right,
                ],
                crack_rows,
            );
            flow.add_table(fonts, &tc_spec);
        }
    }

    // ── Appendices (`Appendix A`, `Appendix B`) ─────────────────────────────────────────────
    let mut appendix_letter = b'A';

    // Appendix: Slice Data (`opts.slice_table`).
    if opts.slice_table {
        let max_output = project.general.data_output.eq_ignore_ascii_case("maximum");
        let slice_targets: Vec<(LemMethod, &SearchResult)> =
            if max_output && results.results.len() > 1 {
                results
                    .results
                    .iter()
                    .filter(|(_, r)| r.lem.ok() && r.slices.n() > 0)
                    .map(|(&m, r)| (m, r))
                    .collect()
            } else {
                results
                    .global_minimum()
                    .filter(|(_, r)| r.slices.n() > 0)
                    .into_iter()
                    .collect()
            };

        if !slice_targets.is_empty() {
            let app_tag = format!("Appendix {}", appendix_letter as char);
            appendix_letter += 1;
            flow.add_h1(fonts, &app_tag, "Governing Slice Data", min_keep_h1);

            for (m, res) in slice_targets {
                table_no += 1;
                let slice_spec = build_slice_data_table(project, m, res, table_no);
                flow.add_table(fonts, &slice_spec);
            }
        }
    }

    // Appendix: Coordinates (`opts.coordinates`).
    if opts.coordinates {
        let app_tag = format!("Appendix {}", appendix_letter as char);
        flow.add_h1(
            fonts,
            &app_tag,
            "Boundary and Slip-Surface Coordinates",
            min_keep_h1,
        );

        if !project.external.is_empty() {
            table_no += 1;
            flow.add_table(
                fonts,
                &build_polyline_coord_table(
                    format!("Table {table_no} — External boundary vertices"),
                    &project.external,
                    units.length_unit(),
                ),
            );
        }
        for (idx, mb) in project.material_boundaries.iter().enumerate() {
            if !mb.is_empty() {
                table_no += 1;
                flow.add_table(
                    fonts,
                    &build_polyline_coord_table(
                        format!("Table {table_no} — Material boundary {} vertices", idx + 1),
                        mb,
                        units.length_unit(),
                    ),
                );
            }
        }
        if let Some(wt) = results
            .geometry
            .water_table
            .as_ref()
            .or(project.water_table.as_ref())
        {
            if !wt.is_empty() {
                table_no += 1;
                flow.add_table(
                    fonts,
                    &build_polyline_coord_table(
                        format!("Table {table_no} — Piezometric water-table vertices"),
                        wt,
                        units.length_unit(),
                    ),
                );
            }
        }
        if let Some(tc) = &project.tension_crack {
            if !tc.is_empty() {
                table_no += 1;
                flow.add_table(
                    fonts,
                    &build_polyline_coord_table(
                        format!("Table {table_no} — Tension crack boundary vertices"),
                        tc,
                        units.length_unit(),
                    ),
                );
            }
        }
        if let Some(us) = &project.surfaces.user_surface {
            if !us.is_empty() {
                table_no += 1;
                flow.add_table(
                    fonts,
                    &build_polyline_coord_table(
                        format!("Table {table_no} — User-defined slip-surface vertices"),
                        us,
                        units.length_unit(),
                    ),
                );
            }
        }
        if let Some((gm, gres)) = results.global_minimum() {
            let x_lo = gres.slices.x_exit.min(gres.slices.x_entry);
            let x_hi = gres.slices.x_exit.max(gres.slices.x_entry);
            let pts = sample_slip_surface(&gres.surface, x_lo, x_hi, 25);
            if !pts.is_empty() {
                table_no += 1;
                flow.add_table(
                    fonts,
                    &build_polyline_coord_table(
                        format!(
                            "Table {table_no} — Governing critical slip-surface profile ({}, {})",
                            gm.display_name(),
                            surface_short_summary(&gres.surface, units.length_unit())
                        ),
                        &pts,
                        units.length_unit(),
                    ),
                );
            }
        }
    }

    // Closing engineering disclaimer.
    flow.ensure_space(28.0);
    flow.add_spacer(4.0);
    let rule_y = flow.cursor_y;
    flow.current_page_mut().ops.push(DrawOp::Line {
        x1: MARGIN_LEFT_PT,
        y1: rule_y,
        x2: MARGIN_LEFT_PT + FRAME_WIDTH_PT,
        y2: rule_y,
        color: Rgb::RULE,
        line_width: 0.5,
        dash: None,
    });
    flow.cursor_y += 6.0;
    flow.add_paragraph(
        fonts,
        &format!(
            "Generated by SlipSurface2D v{APP_VERSION}. Limit equilibrium results depend on the assumed constitutive envelopes, pore-water pressure representation, and search domain; all inputs and engineering conclusions should be independently verified by a qualified geotechnical engineer."
        ),
        FontStyle::Italic,
        7.9,
        10.6,
        Rgb::MUTED,
        0.0,
    );
}

/// Determine physical `(exit_x, entry_x)` ordered by sliding direction.
fn exit_entry_x(slices: &SliceSet) -> (f64, f64) {
    if slices.direction > 0 {
        (slices.x_entry, slices.x_exit)
    } else {
        (slices.x_exit, slices.x_entry)
    }
}

fn surface_short_summary(surf: &SlipSurfaceDef, len_unit: &str) -> String {
    match *surf {
        SlipSurfaceDef::Circular { xc, yc, r } => {
            format!("Circle Xc={xc:.2}, Yc={yc:.2}, R={r:.2} {len_unit}")
        }
        SlipSurfaceDef::Polyline { ref pts } => {
            format!("Polyline ({} pts)", pts.len())
        }
        SlipSurfaceDef::Spline {
            degree, ref ctrl_y, ..
        } => {
            format!("B-Spline (deg {degree}, {} ctrl)", ctrl_y.len())
        }
    }
}

fn build_critical_fs_table(
    results: &AnalysisResults,
    opts: &ReportOptions,
    table_no: usize,
) -> TableSpec {
    let len_u = &results.project.general.units.length_unit();
    let global_m = results.global_minimum().map(|(m, _)| m);
    let mut rows = Vec::new();

    for (&m, res) in &results.results {
        let is_gov = Some(m) == global_m;
        let fs_txt = if res.lem.ok() && res.fos.is_finite() {
            format!("{:.3}", res.fos)
        } else {
            "N/C".to_string()
        };
        let lam_txt = if res.lem.lam.is_finite()
            && (res.lem.lam.abs() > 0.0 || matches!(m, LemMethod::Spencer | LemMethod::Gle))
        {
            format!("{:.4}", res.lem.lam)
        } else {
            "–".to_string()
        };
        let f0_txt = if m == LemMethod::JanbuCorrected && res.lem.janbu_f0.is_finite() {
            format!("{:.3}", res.lem.janbu_f0)
        } else {
            "—".to_string()
        };
        let (exit_x, entry_x) = exit_entry_x(&res.slices);
        let (status_txt, status_col) = if !res.lem.ok() {
            ("Not converged".to_string(), Rgb::BAD)
        } else if !res.lem.admissible {
            ("Inadmissible".to_string(), Rgb::WARN)
        } else if opts.target_fs.is_some() {
            let (lbl, col) = fs_status(res.fos, opts.target_fs);
            (lbl.to_string(), col)
        } else {
            ("Converged".to_string(), Rgb::OK)
        };

        rows.push(
            TableRow::new(vec![
                TableCell::plain(m.display_name()),
                TableCell::plain(m.equilibrium_kind().label()),
                TableCell::styled(
                    fs_txt,
                    if is_gov {
                        FontStyle::Bold
                    } else {
                        FontStyle::SemiBold
                    },
                    if is_gov { Rgb::NAVY_DARK } else { Rgb::INK },
                ),
                TableCell::plain(lam_txt),
                TableCell::plain(f0_txt),
                TableCell::plain(format!("{exit_x:.2}")),
                TableCell::plain(format!("{entry_x:.2}")),
                TableCell::styled(status_txt, FontStyle::SemiBold, status_col),
            ])
            .bold(is_gov),
        );
    }

    for (&m, err) in &results.errors {
        if results.results.contains_key(&m) {
            continue;
        }
        rows.push(TableRow::new(vec![
            TableCell::plain(m.display_name()),
            TableCell::plain(m.equilibrium_kind().label()),
            TableCell::plain("—"),
            TableCell::plain("—"),
            TableCell::plain("—"),
            TableCell::plain("—"),
            TableCell::plain("—"),
            TableCell::styled(format!("Error: {err}"), FontStyle::SemiBold, Rgb::BAD),
        ]));
    }

    TableSpec::standard(
        Some(format!(
            "Table {table_no} — Critical factor of safety summary across evaluated methods"
        )),
        vec![
            "Method".to_string(),
            "Equilibrium".to_string(),
            "FS".to_string(),
            "λ".to_string(),
            "f0".to_string(),
            format!("Exit x [{len_u}]"),
            format!("Entry x [{len_u}]"),
            "Status".to_string(),
        ],
        &[38.0, 28.0, 16.0, 18.0, 14.0, 18.0, 18.0, 24.0],
        vec![
            Align::Left,
            Align::Left,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Left,
        ],
        rows,
    )
}

fn build_convergence_table(results: &AnalysisResults, table_no: usize) -> TableSpec {
    let global_m = results.global_minimum().map(|(m, _)| m);
    let mut rows = Vec::new();

    for (&m, res) in &results.results {
        let is_gov = Some(m) == global_m;
        let fmt_opt = |v: f64, prec: usize| -> String {
            if v.is_finite() {
                format!("{v:.prec$}")
            } else {
                "—".to_string()
            }
        };
        let fmt_sci = |v: f64| -> String {
            if !v.is_finite() {
                "—".to_string()
            } else if v.abs() < 1e-3 && v != 0.0 {
                format!("{v:.2e}")
            } else {
                format!("{v:.4}")
            }
        };
        let status = if !res.lem.converged {
            format!(
                "Not converged{}",
                if res.lem.message.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", res.lem.message)
                }
            )
        } else if !res.lem.admissible {
            format!(
                "Inadmissible{}",
                if res.lem.issue.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", res.lem.issue)
                }
            )
        } else {
            "Converged & admissible".to_string()
        };

        rows.push(
            TableRow::new(vec![
                TableCell::plain(m.display_name()),
                TableCell::plain(fmt_opt(res.fos, 4)),
                TableCell::plain(res.lem.iterations.to_string()),
                TableCell::plain(fmt_opt(res.lem.m_alpha_min, 3)),
                TableCell::plain(fmt_sci(res.lem.force_residual)),
                TableCell::plain(fmt_sci(res.lem.moment_residual)),
                TableCell::plain(res.n_evals.to_string()),
                TableCell::plain(status),
            ])
            .bold(is_gov),
        );
    }

    TableSpec::standard(
        Some(format!(
            "Table {table_no} — Solver iterations, m_α,min, and equilibrium residuals"
        )),
        vec![
            "Method".to_string(),
            "FS".to_string(),
            "Iter.".to_string(),
            "m_α,min".to_string(),
            "Force Res.".to_string(),
            "Moment Res.".to_string(),
            "Trials".to_string(),
            "Diagnostics".to_string(),
        ],
        &[36.0, 17.0, 12.0, 17.0, 20.0, 21.0, 15.0, 36.0],
        vec![
            Align::Left,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Left,
        ],
        rows,
    )
}

/// Draw a crisp vector horizontal Factor-of-Safety comparison bar chart directly onto `flow`.
fn draw_fs_bar_chart(
    flow: &mut FlowBuilder,
    fonts: &FontSet,
    results: &AnalysisResults,
    target_fs: Option<f64>,
) {
    let items: Vec<(LemMethod, f64)> = results
        .results
        .iter()
        .filter(|(_, r)| r.lem.ok() && r.fos.is_finite())
        .map(|(&m, r)| (m, r.fos))
        .collect();
    if items.is_empty() {
        return;
    }

    let row_h = 16.5;
    let chart_h = 28.0 + (items.len() as f64) * row_h + 18.0;
    flow.ensure_space(chart_h + 8.0);

    let x0 = MARGIN_LEFT_PT;
    let y0 = flow.cursor_y;
    let page = flow.current_page_mut();

    page.ops.push(DrawOp::FillRect {
        x: x0,
        y: y0,
        w: FRAME_WIDTH_PT,
        h: chart_h,
        color: Rgb::ZEBRA,
    });
    page.ops.push(DrawOp::StrokeRect {
        x: x0,
        y: y0,
        w: FRAME_WIDTH_PT,
        h: chart_h,
        color: Rgb::RULE,
        line_width: 0.5,
    });

    page.ops.push(DrawOp::TextLine {
        x: x0 + 10.0,
        baseline_y: y0 + 14.5,
        text: "Factor of Safety Comparison by Method".to_string(),
        style: FontStyle::SemiBold,
        size_pt: 8.8,
        color: Rgb::NAVY,
    });

    let max_fs = items
        .iter()
        .map(|(_, f)| *f)
        .fold(target_fs.unwrap_or(1.5), f64::max);
    let x_max_val = ((max_fs * 1.18 * 2.0).ceil() * 0.5).max(1.5);

    let bar_x0 = x0 + 118.0;
    let bar_max_w = FRAME_WIDTH_PT - 160.0;
    let bars_top = y0 + 23.0;
    let bars_bot = bars_top + (items.len() as f64) * row_h;

    // Vertical scale gridlines & bottom ticks.
    let n_ticks = 5usize;
    for k in 0..=n_ticks {
        let val = (k as f64 / n_ticks as f64) * x_max_val;
        let gx = bar_x0 + (val / x_max_val) * bar_max_w;
        page.ops.push(DrawOp::Line {
            x1: gx,
            y1: bars_top - 2.0,
            x2: gx,
            y2: bars_bot + 2.0,
            color: Rgb::RULE,
            line_width: 0.4,
            dash: None,
        });
        let lbl = format!("{val:.2}");
        let lw = fonts.measure_line(FontStyle::Regular, &lbl, 7.3);
        page.ops.push(DrawOp::TextLine {
            x: gx - 0.5 * lw,
            baseline_y: bars_bot + 11.5,
            text: lbl,
            style: FontStyle::Regular,
            size_pt: 7.3,
            color: Rgb::MUTED,
        });
    }

    for (idx, (m, fos)) in items.iter().enumerate() {
        let ry = bars_top + (idx as f64) * row_h;
        let bar_w = ((fos / x_max_val).clamp(0.0, 1.0) * bar_max_w).max(2.0);
        let bar_col = if target_fs.is_some() {
            fs_status(*fos, target_fs).1
        } else {
            Rgb::ACCENT
        };

        page.ops.push(DrawOp::TextLine {
            x: x0 + 10.0,
            baseline_y: ry + 11.2,
            text: m.display_name().to_string(),
            style: FontStyle::Regular,
            size_pt: 8.2,
            color: Rgb::INK,
        });
        page.ops.push(DrawOp::FillRect {
            x: bar_x0,
            y: ry + 3.0,
            w: bar_w,
            h: row_h - 6.0,
            color: bar_col,
        });
        page.ops.push(DrawOp::TextLine {
            x: bar_x0 + bar_w + 5.0,
            baseline_y: ry + 11.2,
            text: format!("{fos:.3}"),
            style: FontStyle::SemiBold,
            size_pt: 8.1,
            color: Rgb::INK,
        });
    }

    // Target FS vertical dashed reference line.
    if let Some(target) = target_fs.filter(|&t| t > 0.0 && t.is_finite() && t <= x_max_val) {
        let tx = bar_x0 + (target / x_max_val) * bar_max_w;
        page.ops.push(DrawOp::Line {
            x1: tx,
            y1: bars_top - 4.0,
            x2: tx,
            y2: bars_bot + 3.0,
            color: Rgb::BAD,
            line_width: 1.1,
            dash: Some((3.5, 2.5)),
        });
        let t_lbl = format!("Target = {target:.2}");
        let tw = fonts.measure_line(FontStyle::SemiBold, &t_lbl, 7.6);
        page.ops.push(DrawOp::TextLine {
            x: (tx - tw - 4.0).max(bar_x0 + 2.0),
            baseline_y: y0 + 14.5,
            text: t_lbl,
            style: FontStyle::SemiBold,
            size_pt: 7.6,
            color: Rgb::BAD,
        });
    }

    flow.cursor_y += chart_h + 8.0;
}

fn collect_engineering_cautions(results: &AnalysisResults) -> Vec<String> {
    let mut notes = method_notes(results);
    let mut push_unique = |msg: String| {
        if !notes.contains(&msg) {
            notes.push(msg);
        }
    };

    let p = &results.project;
    let is_reinforced =
        !p.supports.is_empty() || !p.support_patterns.is_empty() || !p.facings.is_empty();
    if is_reinforced && results.results.contains_key(&LemMethod::JanbuCorrected) {
        push_unique(
            "Janbu corrected: the correction factor f0 is empirical and was derived for unreinforced slopes; cross-check with Spencer or GLE/Morgenstern-Price.".to_string(),
        );
    }

    for (&m, res) in &results.results {
        if !res.lem.admissible && !res.lem.issue.is_empty() {
            push_unique(format!("{}: {}", m.display_name(), res.lem.issue));
        }
        // Check non-convexity (`alpha` reversals along slice sequence).
        if res.slices.alpha.len() >= 3 {
            let mut inc = 0usize;
            let mut dec = 0usize;
            for w in res.slices.alpha.windows(2) {
                if w[1] - w[0] > 1e-4 {
                    inc += 1;
                } else if w[0] - w[1] > 1e-4 {
                    dec += 1;
                }
            }
            if inc > 0 && dec > 0 {
                push_unique(format!(
                    "{}: the critical slip surface is non-convex (base inclination α reverses sign gradient).",
                    m.display_name()
                ));
            }
        }
    }

    notes
}

fn format_support_type_params(st: &SupportType, units: &ss2d_core::UnitSystem) -> String {
    match st.kind {
        SupportKind::EndAnchored => format!(
            "T = {:.1} kN, s = {:.2} {}, L = {:.2} {}",
            st.tensile,
            st.spacing,
            units.length_unit(),
            st.length,
            units.length_unit()
        ),
        SupportKind::GroutedTieback => format!(
            "T = {:.1} kN, s = {:.2} {}, bond = {:.1} {}, L_bond = {:.2} {}",
            st.tensile,
            st.spacing,
            units.length_unit(),
            st.bond_strength,
            units.line_force_unit(),
            st.bond_length,
            units.length_unit()
        ),
        SupportKind::SoilNail => format!(
            "T = {:.1} kN, plate = {:.1} kN, s = {:.2} {}, bond = {:.1} {}",
            st.tensile,
            st.plate,
            st.spacing,
            units.length_unit(),
            st.bond_strength,
            units.line_force_unit()
        ),
        SupportKind::Geotextile => format!(
            "T = {:.1} {}, pullout = {:.1} {}",
            st.tensile,
            units.line_force_unit(),
            st.pullout,
            units.stress_unit()
        ),
        SupportKind::Geosynthetic => format!(
            "T = {:.1} {}, cov = {:.0}%, anch = {}, ca = {:.1} {}, δ = {:.1}°",
            st.tensile,
            units.line_force_unit(),
            st.coverage,
            st.anchorage.display_name(),
            st.adhesion,
            units.stress_unit(),
            st.interface_friction
        ),
        SupportKind::MicroPile | SupportKind::BoredPile => format!(
            "V_pile = {:.1} kN, s = {:.2} {}, L = {:.2} {}",
            st.pile_shear,
            st.spacing,
            units.length_unit(),
            st.length,
            units.length_unit()
        ),
    }
}

/// Evaluate solved instantaneous `(c_kpa, phi_deg)` on a slice base across all 12 `MaterialModel`s.
fn solved_slice_strength(
    spec: &MaterialSpec,
    sigma_n_eff: f64,
    y_base: f64,
    sigma_v_eff: Option<f64>,
) -> (f64, f64) {
    let sn = sigma_n_eff.max(0.0);
    match spec.model {
        MaterialModel::MohrCoulomb | MaterialModel::HardeningSoil => (spec.c, spec.phi),
        MaterialModel::Undrained => (spec.su, 0.0),
        MaterialModel::UndrainedDepth => {
            let su = if spec.su_y_top > spec.su_y_bottom {
                let t = ((y_base - spec.su_y_bottom) / (spec.su_y_top - spec.su_y_bottom))
                    .clamp(0.0, 1.0);
                spec.su_bottom + t * (spec.su_top - spec.su_bottom)
            } else {
                spec.su_top
            };
            (su.max(0.0), 0.0)
        }
        MaterialModel::Shansep => {
            let ocr = if spec.ocr_y_top > spec.ocr_y_bottom {
                let t = ((y_base - spec.ocr_y_bottom) / (spec.ocr_y_top - spec.ocr_y_bottom))
                    .clamp(0.0, 1.0);
                spec.ocr_bottom + t * (spec.ocr - spec.ocr_bottom)
            } else {
                spec.ocr
            };
            let sv = sigma_v_eff.unwrap_or(sn).max(0.0);
            let su = spec.shansep_su_min + spec.shansep_s * sv * ocr.max(1.0).powf(spec.shansep_m);
            (su.max(0.0), 0.0)
        }
        MaterialModel::PowerLaw => {
            let pa = spec.reference_pressure.max(1e-6);
            let u = 1.0 + sn / pa;
            let tau = spec.coefficient * pa * u.powf(spec.exponent);
            let slope = spec.coefficient * spec.exponent * u.powf(spec.exponent - 1.0);
            let inst = clip_friction(tau, slope, sn, 70.0);
            (inst.c, inst.tan_phi.atan().to_degrees())
        }
        MaterialModel::PowerCurve => {
            let u = (sn + spec.pc_d).max(1e-9);
            let tau = spec.pc_a * u.powf(spec.pc_b) + spec.pc_c;
            let slope = spec.pc_a * spec.pc_b * u.powf(spec.pc_b - 1.0);
            let inst = clip_friction(tau, slope, sn, 70.0);
            (inst.c, inst.tan_phi.atan().to_degrees())
        }
        MaterialModel::BartonBandis => {
            let ratio = (spec.bb_ln / spec.bb_l0.max(1e-6)).max(1e-6);
            let jrc_n = spec.bb_jrc * ratio.powf(-0.02 * spec.bb_jrc);
            let jcs_n = spec.bb_jcs * ratio.powf(-0.03 * spec.bb_jrc);
            if sn <= 1e-6 {
                (0.0, (spec.bb_phir + jrc_n).clamp(0.0, 70.0))
            } else {
                let ang_deg =
                    (spec.bb_phir + jrc_n * (jcs_n / sn).max(1.0).log10()).clamp(0.0, 70.0);
                let tau = sn * ang_deg.to_radians().tan();
                let eps = (1e-4 * sn).max(1e-5);
                let sn2 = sn + eps;
                let ang2 = (spec.bb_phir + jrc_n * (jcs_n / sn2).max(1.0).log10()).clamp(0.0, 70.0);
                let slope = (sn2 * ang2.to_radians().tan() - tau) / eps;
                let inst = clip_friction(tau, slope, sn, 70.0);
                (inst.c, inst.tan_phi.atan().to_degrees())
            }
        }
        MaterialModel::CniRockMass => {
            let sc = spec.cni_sigma_c.max(1e-6);
            let u = ((sn + spec.cni_t) / sc).max(1e-9);
            let tau = spec.cni_a * sc * u.powf(spec.cni_n);
            let slope = spec.cni_a * spec.cni_n * u.powf(spec.cni_n - 1.0);
            let inst = clip_friction(tau, slope, sn, 70.0);
            (inst.c, inst.tan_phi.atan().to_degrees())
        }
        MaterialModel::HoekBrown | MaterialModel::HoekBrownDirect => {
            // First consult `EvaluatedMaterial` in case upstream provides a Balmer table; if it
            // returns zero/stub MC defaults on an HB spec, evaluate exact Balmer (1952) / Hoek et al. (2002)!
            let (mb, s, a) = if spec.model == MaterialModel::HoekBrown {
                let d = spec.d.clamp(0.0, 1.0);
                let gsi = spec.gsi.clamp(1.0, 100.0);
                let mb = spec.mi * ((gsi - 100.0) / (28.0 - 14.0 * d)).exp();
                let s = ((gsi - 100.0) / (9.0 - 3.0 * d)).exp();
                let a = 0.5 + ((1.0 / 6.0) * ((-gsi / 15.0).exp() - (-20.0_f64 / 3.0).exp()));
                (mb, s, a)
            } else {
                (spec.hb_mb, spec.hb_s, spec.hb_a)
            };
            let sci = spec.sigma_ci.max(1.0);
            // Invert Balmer normal stress `sigma_n(sigma_3)` via damped Newton / bisection.
            let s3_min = if s > 0.0 {
                -s * sci / mb.max(1e-9) * 0.999
            } else {
                0.0
            };
            let eval_balmer = |s3: f64| -> (f64, f64, f64) {
                let term = (mb * s3 / sci + s).max(1e-12);
                let ds1_ds3 = 1.0 + a * mb * term.powf(a - 1.0);
                let s1 = s3 + sci * term.powf(a);
                let sn_b = s3 + (s1 - s3) / (ds1_ds3 + 1.0);
                let tau_b = (s1 - s3) * ds1_ds3.max(0.0).sqrt() / (ds1_ds3 + 1.0);
                let phi_rad = ((ds1_ds3 - 1.0) / (2.0 * ds1_ds3.max(1e-12).sqrt())).asin();
                (sn_b, tau_b, phi_rad.tan())
            };
            let mut lo = s3_min.max(0.0);
            let mut hi = (sn * 2.0 + sci * 0.05).max(10.0);
            while eval_balmer(hi).0 < sn && hi < 1e9 {
                hi *= 2.5;
            }
            for _ in 0..42 {
                let mid = 0.5 * (lo + hi);
                if eval_balmer(mid).0 < sn {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let (_, tau, slope) = eval_balmer(0.5 * (lo + hi));
            let inst = clip_friction(tau, slope, sn, 70.0);
            (inst.c, inst.tan_phi.atan().to_degrees())
        }
        MaterialModel::Sanisand => {
            if let Ok(ev) = EvaluatedMaterial::from_spec(spec.clone()) {
                let st = ev.evaluate(StrengthContext {
                    sigma_n_eff: sn,
                    sigma_v_eff,
                    elevation_y: Some(y_base),
                });
                if st.tan_phi > 0.0 || st.c > 0.0 {
                    return (st.c, st.tan_phi.atan().to_degrees());
                }
            }
            let ec = spec.ss_ec0
                - spec.ss_lambda * (sn / spec.ss_pat.max(1e-3)).max(1e-4).powf(spec.ss_xi);
            let psi = spec.ss_e - ec;
            let mb = spec.ss_m * (-spec.ss_nb * psi).exp();
            let sin_phi = (3.0 * mb / (6.0 + mb)).clamp(0.0, 0.93969);
            (0.0, sin_phi.asin().to_degrees())
        }
    }
}

fn build_slice_data_table(
    project: &Project,
    method: LemMethod,
    res: &SearchResult,
    table_no: usize,
) -> TableSpec {
    let sl = &res.slices;
    let n = sl.n();
    let mut rows = Vec::with_capacity(n);

    for i in 0..n {
        let xm = sl.xm.get(i).copied().unwrap_or(0.0);
        let b = sl.b.get(i).copied().unwrap_or(0.0);
        let yb = sl.y_base.get(i).copied().unwrap_or(0.0);
        let yt = sl.y_top.get(i).copied().unwrap_or(yb);
        let h = (yt - yb).max(0.0);
        let alpha_deg = sl.alpha.get(i).copied().unwrap_or(0.0).to_degrees();
        let l = sl.l.get(i).copied().unwrap_or(b).max(1e-12);
        let w = sl.w.get(i).copied().unwrap_or(0.0);
        let u = sl.u.get(i).copied().unwrap_or(0.0);
        let n_eff = res.lem.base_normal_eff.get(i).copied().unwrap_or(0.0);
        let s_mob = res.lem.base_shear_mob.get(i).copied().unwrap_or(0.0);
        let sigma_n = n_eff / l;
        let tau_mob = s_mob / l;

        let mat_idx = sl.mat_idx.get(i).copied().unwrap_or(0);
        let mat = project.materials.get(mat_idx);
        let (c_val, phi_val) = match mat {
            Some(spec) => solved_slice_strength(spec, sigma_n, yb, sl.sigma_v_eff.get(i).copied()),
            None => (0.0, 0.0),
        };
        let mat_name = mat.map_or("—", |m| m.name.as_str());

        rows.push(TableRow::new(vec![
            TableCell::plain((i + 1).to_string()),
            TableCell::plain(format!("{xm:.2}")),
            TableCell::plain(format!("{b:.2}")),
            TableCell::plain(format!("{yb:.2}")),
            TableCell::plain(format!("{h:.2}")),
            TableCell::plain(format!("{alpha_deg:.1}")),
            TableCell::plain(format!("{l:.2}")),
            TableCell::plain(format!("{w:.1}")),
            TableCell::plain(format!("{u:.1}")),
            TableCell::plain(format!("{c_val:.1}")),
            TableCell::plain(format!("{phi_val:.1}")),
            TableCell::plain(format!("{sigma_n:.1}")),
            TableCell::plain(format!("{tau_mob:.1}")),
            TableCell::plain(mat_name),
        ]));
    }

    let u = &project.general.units;
    TableSpec::compact(
        Some(format!(
            "Table {table_no} — Slice geometry, weights, pore pressures, and base stresses ({}, FS = {:.3}, {} slices; lengths [{}], W [{}], stresses [{}])",
            method.display_name(),
            res.fos,
            n,
            u.length_unit(),
            u.line_force_unit(),
            u.stress_unit()
        )),
        vec![
            "#".to_string(),
            "x_mid".to_string(),
            "b".to_string(),
            "y_base".to_string(),
            "h".to_string(),
            "α°".to_string(),
            "l".to_string(),
            "W".to_string(),
            "u".to_string(),
            "c′".to_string(),
            "φ′°".to_string(),
            "σ′_n".to_string(),
            "τ_mob".to_string(),
            "Material".to_string(),
        ],
        &[
            7.5, 11.5, 9.5, 11.5, 9.5, 10.0, 9.5, 13.0, 11.5, 11.0, 10.0, 13.5, 13.5, 32.5,
        ],
        vec![
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Left,
        ],
        rows,
    )
}

fn build_polyline_coord_table(caption: String, pts: &[Point2], len_unit: &str) -> TableSpec {
    // Arrange coordinates in compact 2-up pairs (`Pt # | x | y | Pt # | x | y`) when > 8 vertices
    // so coordinate appendices remain crisp and readable without wasting horizontal page width!
    if pts.len() > 8 {
        let half = pts.len().div_ceil(2);
        let mut rows = Vec::with_capacity(half);
        for i in 0..half {
            let p_left = pts[i];
            let mut cells = vec![
                TableCell::plain((i + 1).to_string()),
                TableCell::plain(format!("{:.3}", p_left.x)),
                TableCell::plain(format!("{:.3}", p_left.y)),
            ];
            if let Some(&p_right) = pts.get(i + half) {
                cells.push(TableCell::plain((i + half + 1).to_string()));
                cells.push(TableCell::plain(format!("{:.3}", p_right.x)));
                cells.push(TableCell::plain(format!("{:.3}", p_right.y)));
            } else {
                cells.push(TableCell::plain(""));
                cells.push(TableCell::plain(""));
                cells.push(TableCell::plain(""));
            }
            rows.push(TableRow::new(cells));
        }
        TableSpec::standard(
            Some(caption),
            vec![
                "Pt #".to_string(),
                format!("x [{len_unit}]"),
                format!("y [{len_unit}]"),
                "Pt #".to_string(),
                format!("x [{len_unit}]"),
                format!("y [{len_unit}]"),
            ],
            &[17.0, 35.0, 35.0, 17.0, 35.0, 35.0],
            vec![
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
            ],
            rows,
        )
    } else {
        let rows = pts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                TableRow::new(vec![
                    TableCell::plain((i + 1).to_string()),
                    TableCell::plain(format!("{:.3}", p.x)),
                    TableCell::plain(format!("{:.3}", p.y)),
                ])
            })
            .collect();
        TableSpec::standard(
            Some(caption),
            vec![
                "Point #".to_string(),
                format!("x [{len_unit}]"),
                format!("y [{len_unit}]"),
            ],
            &[34.0, 70.0, 70.0],
            vec![Align::Right, Align::Right, Align::Right],
            rows,
        )
    }
}

fn stamp_headers_and_footers(pages: &mut [PagePlan], fonts: &FontSet, opts: &ReportOptions) {
    let total = pages.len();
    for (idx, page) in pages.iter_mut().enumerate() {
        let page_num = idx + 1;
        if page.is_cover {
            let cover_foot = format!(
                "SlipSurface2D v{APP_VERSION}   •   {}   •   Page 1 of {total}",
                opts.date
            );
            let fw = fonts.measure_line(FontStyle::Regular, &cover_foot, 8.0);
            page.ops.push(DrawOp::TextLine {
                x: MARGIN_LEFT_PT + 0.5 * (FRAME_WIDTH_PT - fw),
                baseline_y: A4_HEIGHT_PT - 11.0 * PT_PER_MM,
                text: cover_foot,
                style: FontStyle::Regular,
                size_pt: 8.0,
                color: Rgb::MUTED,
            });
            continue;
        }

        // Running Header (`y = 13.5 mm`, rule at `16.0 mm`).
        let head_y = 13.5 * PT_PER_MM;
        let rule_top_y = 16.0 * PT_PER_MM;
        let left_head = fonts
            .wrap_text(FontStyle::SemiBold, &opts.title, 8.0, FRAME_WIDTH_PT * 0.55)
            .into_iter()
            .next()
            .unwrap_or_default();
        let right_raw = if opts.report_no.trim().is_empty() {
            opts.project.clone()
        } else {
            format!("{}  |  {}", opts.project, opts.report_no)
        };
        let right_head = fonts
            .wrap_text(FontStyle::Regular, &right_raw, 8.0, FRAME_WIDTH_PT * 0.42)
            .into_iter()
            .next()
            .unwrap_or_default();
        let rw = fonts.measure_line(FontStyle::Regular, &right_head, 8.0);

        page.ops.push(DrawOp::TextLine {
            x: MARGIN_LEFT_PT,
            baseline_y: head_y,
            text: left_head,
            style: FontStyle::SemiBold,
            size_pt: 8.0,
            color: Rgb::NAVY,
        });
        page.ops.push(DrawOp::TextLine {
            x: MARGIN_LEFT_PT + FRAME_WIDTH_PT - rw,
            baseline_y: head_y,
            text: right_head,
            style: FontStyle::Regular,
            size_pt: 8.0,
            color: Rgb::MUTED,
        });
        page.ops.push(DrawOp::Line {
            x1: MARGIN_LEFT_PT,
            y1: rule_top_y,
            x2: MARGIN_LEFT_PT + FRAME_WIDTH_PT,
            y2: rule_top_y,
            color: Rgb::RULE,
            line_width: 0.5,
            dash: None,
        });

        // Running Footer (`rule` at `A4_HEIGHT_PT - 15.5 mm`, text at `A4_HEIGHT_PT - 11.2 mm`).
        let rule_bot_y = A4_HEIGHT_PT - 15.5 * PT_PER_MM;
        let foot_y = A4_HEIGHT_PT - 11.2 * PT_PER_MM;
        page.ops.push(DrawOp::Line {
            x1: MARGIN_LEFT_PT,
            y1: rule_bot_y,
            x2: MARGIN_LEFT_PT + FRAME_WIDTH_PT,
            y2: rule_bot_y,
            color: Rgb::RULE,
            line_width: 0.5,
            dash: None,
        });

        let brand_foot = format!("SlipSurface2D v{APP_VERSION}");
        page.ops.push(DrawOp::TextLine {
            x: MARGIN_LEFT_PT,
            baseline_y: foot_y,
            text: brand_foot,
            style: FontStyle::Regular,
            size_pt: 8.0,
            color: Rgb::MUTED,
        });

        let dw = fonts.measure_line(FontStyle::Regular, &opts.date, 8.0);
        page.ops.push(DrawOp::TextLine {
            x: MARGIN_LEFT_PT + 0.5 * (FRAME_WIDTH_PT - dw),
            baseline_y: foot_y,
            text: opts.date.clone(),
            style: FontStyle::Regular,
            size_pt: 8.0,
            color: Rgb::MUTED,
        });

        let pg_str = format!("Page {page_num} of {total}");
        let pw = fonts.measure_line(FontStyle::SemiBold, &pg_str, 8.0);
        page.ops.push(DrawOp::TextLine {
            x: MARGIN_LEFT_PT + FRAME_WIDTH_PT - pw,
            baseline_y: foot_y,
            text: pg_str,
            style: FontStyle::SemiBold,
            size_pt: 8.0,
            color: Rgb::NAVY,
        });
    }
}

#[inline]
fn pdf_y(top_down_y: f64) -> f32 {
    (A4_HEIGHT_PT - top_down_y) as f32
}

fn serialize_pdf(
    pages: &[PagePlan],
    headings: &[HeadingAnchor],
    body_page_offset: usize,
    fonts: &mut FontSet,
    images: &[EmbeddedImage],
    opts: &ReportOptions,
) -> Result<Vec<u8>> {
    let mut pdf = Pdf::new();
    let mut alloc = Ref::new(1);

    let catalog_ref = alloc.bump();
    let info_ref = alloc.bump();
    let pages_ref = alloc.bump();

    // Pre-allocate font Type0 refs for all 4 bundled Source Sans 3 faces.
    let font_refs: [Ref; 4] = [alloc.bump(), alloc.bump(), alloc.bump(), alloc.bump()];

    // Pre-allocate image XObject refs.
    let image_refs: Vec<Ref> = (0..images.len()).map(|_| alloc.bump()).collect();
    let image_names: Vec<String> = (0..images.len()).map(|i| format!("Im{i}")).collect();

    // Pre-allocate page & content stream refs.
    let page_refs: Vec<Ref> = (0..pages.len()).map(|_| alloc.bump()).collect();
    let content_refs: Vec<Ref> = (0..pages.len()).map(|_| alloc.bump()).collect();

    // Build compressed page content streams first so `fonts` records every used glyph ID!
    let mut page_images_used: Vec<Vec<usize>> = Vec::with_capacity(pages.len());
    let mut compressed_contents: Vec<Vec<u8>> = Vec::with_capacity(pages.len());

    for page_plan in pages {
        let mut content = Content::new();
        let mut used_imgs = Vec::new();

        for op in &page_plan.ops {
            match op {
                DrawOp::FillRect { x, y, w, h, color } => {
                    let (r, g, b) = color.to_pdf_f32();
                    content.save_state();
                    content.set_fill_rgb(r, g, b);
                    content.rect(*x as f32, pdf_y(*y + *h), *w as f32, *h as f32);
                    content.fill_nonzero();
                    content.restore_state();
                }
                DrawOp::StrokeRect {
                    x,
                    y,
                    w,
                    h,
                    color,
                    line_width,
                } => {
                    let (r, g, b) = color.to_pdf_f32();
                    content.save_state();
                    content.set_stroke_rgb(r, g, b);
                    content.set_line_width(*line_width as f32);
                    content.rect(*x as f32, pdf_y(*y + *h), *w as f32, *h as f32);
                    content.stroke();
                    content.restore_state();
                }
                DrawOp::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                    line_width,
                    dash,
                } => {
                    let (r, g, b) = color.to_pdf_f32();
                    content.save_state();
                    content.set_stroke_rgb(r, g, b);
                    content.set_line_width(*line_width as f32);
                    if let Some((d0, d1)) = dash {
                        content.set_dash_pattern([*d0 as f32, *d1 as f32], 0.0);
                    }
                    content.move_to(*x1 as f32, pdf_y(*y1));
                    content.line_to(*x2 as f32, pdf_y(*y2));
                    content.stroke();
                    content.restore_state();
                }
                DrawOp::FillCircle { cx, cy, r, color } => {
                    let (cr, cg, cb) = color.to_pdf_f32();
                    let x = *cx as f32;
                    let y = pdf_y(*cy);
                    let rad = *r as f32;
                    let k = 0.552_284_8 * rad;
                    content.save_state();
                    content.set_fill_rgb(cr, cg, cb);
                    content.move_to(x + rad, y);
                    content.cubic_to(x + rad, y + k, x + k, y + rad, x, y + rad);
                    content.cubic_to(x - k, y + rad, x - rad, y + k, x - rad, y);
                    content.cubic_to(x - rad, y - k, x - k, y - rad, x, y - rad);
                    content.cubic_to(x + k, y - rad, x + rad, y - k, x + rad, y);
                    content.close_path();
                    content.fill_nonzero();
                    content.restore_state();
                }
                DrawOp::TextLine {
                    x,
                    baseline_y,
                    text,
                    style,
                    size_pt,
                    color,
                } => {
                    if text.is_empty() {
                        continue;
                    }
                    let tj_items = fonts.encode_tj(*style, text);
                    if tj_items.is_empty() {
                        continue;
                    }
                    let (r, g, b) = color.to_pdf_f32();
                    content.save_state();
                    content.set_fill_rgb(r, g, b);
                    content.begin_text();
                    content.set_font(Name(style.resource_name()), *size_pt as f32);
                    content.set_text_matrix([1.0, 0.0, 0.0, 1.0, *x as f32, pdf_y(*baseline_y)]);
                    let mut positioned = content.show_positioned();
                    let mut items = positioned.items();
                    for item in &tj_items {
                        match item {
                            TjItem::GlyphBytes(bytes) => {
                                items.show(Str(bytes));
                            }
                            TjItem::KernThousandths(adj) => {
                                items.adjust(*adj);
                            }
                        }
                    }
                    items.finish();
                    positioned.finish();
                    content.end_text();
                    content.restore_state();
                }
                DrawOp::Image {
                    image_id,
                    x,
                    y,
                    w,
                    h,
                } => {
                    if !used_imgs.contains(image_id) {
                        used_imgs.push(*image_id);
                    }
                    content.save_state();
                    content.transform([*w as f32, 0.0, 0.0, *h as f32, *x as f32, pdf_y(*y + *h)]);
                    content.x_object(Name(image_names[*image_id].as_bytes()));
                    content.restore_state();
                }
            }
        }

        compressed_contents.push(zlib_compress(&content.finish())?);
        page_images_used.push(used_imgs);
    }

    // Build PDF Outlines (bookmarks) if sections exist.
    let outlines_ref = if !headings.is_empty() {
        Some(write_pdf_outlines(
            &mut pdf,
            &mut alloc,
            headings,
            body_page_offset,
            &page_refs,
        ))
    } else {
        None
    };

    // Write Catalog & Document Info.
    {
        let mut cat = pdf.catalog(catalog_ref);
        cat.pages(pages_ref);
        if let Some(o_ref) = outlines_ref {
            cat.outlines(o_ref);
        }
        cat.finish();
    }
    {
        let subject_str = format!(
            "{} — {}",
            opts.project,
            if opts.analysis.is_empty() {
                "Slope Stability Analysis"
            } else {
                &opts.analysis
            }
        );
        let creator_str = format!("SlipSurface2D v{APP_VERSION}");

        let mut info = pdf.document_info(info_ref);
        info.title(TextStr(&opts.title));
        if !opts.author.is_empty() {
            info.author(TextStr(&opts.author));
        }
        info.subject(TextStr(&subject_str));
        info.creator(TextStr(&creator_str));
        info.producer(TextStr("SlipSurface2D Pure-Rust PDF Engine"));
        info.finish();
    }

    // Write Pages tree root.
    pdf.pages(pages_ref)
        .kids(page_refs.iter().copied())
        .count(page_refs.len() as i32);

    // Embed all used bundled Source Sans 3 Type0 + CIDFontType2 + ToUnicode fonts.
    let mut embedded_styles = Vec::new();
    for style in FontStyle::ALL {
        if !fonts.is_style_used(style) {
            continue;
        }
        embedded_styles.push(style);
        write_embedded_truetype_font(&mut pdf, &mut alloc, font_refs[style.index()], fonts, style)?;
    }

    // Write Image XObjects.
    for (i, img) in images.iter().enumerate() {
        let mut xobj = pdf.image_xobject(image_refs[i], &img.compressed_rgb);
        xobj.filter(Filter::FlateDecode);
        xobj.width(img.width as i32);
        xobj.height(img.height as i32);
        xobj.color_space().device_rgb();
        xobj.bits_per_component(8);
        xobj.interpolate(true);
        xobj.finish();
    }

    // Write individual Pages, Link Annotations, and compressed Content Streams.
    for (p_idx, page_plan) in pages.iter().enumerate() {
        let mut annot_refs = Vec::with_capacity(page_plan.links.len());
        for link in &page_plan.links {
            if let Some(&target_page_ref) = page_refs.get(link.target_page) {
                let a_ref = alloc.bump();
                annot_refs.push(a_ref);
                let mut annot = pdf.annotation(a_ref);
                annot.subtype(pdf_writer::types::AnnotationType::Link);
                annot.rect(Rect::new(
                    link.x as f32,
                    pdf_y(link.y_top + link.h),
                    (link.x + link.w) as f32,
                    pdf_y(link.y_top),
                ));
                annot.border(0.0, 0.0, 0.0, None);
                annot
                    .action()
                    .action_type(ActionType::GoTo)
                    .destination()
                    .page(target_page_ref)
                    .xyz(
                        MARGIN_LEFT_PT as f32,
                        pdf_y((link.target_y_top - 8.0).max(0.0)),
                        None,
                    );
                annot.finish();
            }
        }

        {
            let mut page = pdf.page(page_refs[p_idx]);
            page.parent(pages_ref);
            page.media_box(Rect::new(0.0, 0.0, A4_WIDTH_PT as f32, A4_HEIGHT_PT as f32));
            page.contents(content_refs[p_idx]);

            let mut res = page.resources();
            if !embedded_styles.is_empty() {
                let mut f_dict = res.fonts();
                for &style in &embedded_styles {
                    f_dict.pair(Name(style.resource_name()), font_refs[style.index()]);
                }
                f_dict.finish();
            }
            if !page_images_used[p_idx].is_empty() {
                let mut x_dict = res.x_objects();
                for &img_id in &page_images_used[p_idx] {
                    x_dict.pair(Name(image_names[img_id].as_bytes()), image_refs[img_id]);
                }
                x_dict.finish();
            }
            res.finish();

            if !annot_refs.is_empty() {
                page.insert(Name(b"Annots"))
                    .array()
                    .items(annot_refs)
                    .finish();
            }
            page.finish();
        }

        pdf.stream(content_refs[p_idx], &compressed_contents[p_idx])
            .filter(Filter::FlateDecode)
            .finish();
    }

    Ok(pdf.finish())
}

fn write_embedded_truetype_font(
    pdf: &mut Pdf,
    alloc: &mut Ref,
    type0_ref: Ref,
    fonts: &FontSet,
    style: FontStyle,
) -> Result<()> {
    let cid_ref = alloc.bump();
    let desc_ref = alloc.bump();
    let font_file_ref = alloc.bump();
    let cmap_ref = alloc.bump();

    let face = fonts.face(style);
    let base_name = style.base_font_name();

    // 1. Type0 composite root font (`/Encoding /Identity-H`).
    {
        let mut t0 = pdf.type0_font(type0_ref);
        t0.base_font(Name(base_name));
        t0.encoding_predefined(Name(b"Identity-H"));
        t0.descendant_font(cid_ref);
        t0.to_unicode(cmap_ref);
        t0.finish();
    }

    // 2. CIDFontType2 descendant dictionary with exact glyph advance widths `/W`.
    {
        let widths = fonts.used_widths(style);
        let mut cid = pdf.cid_font(cid_ref);
        cid.subtype(CidFontType::Type2);
        cid.base_font(Name(base_name));
        cid.system_info(SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        });
        cid.font_descriptor(desc_ref);
        cid.default_width(500.0);
        let mut w_arr = cid.widths();
        for (gid, w) in widths {
            w_arr.same(gid, gid, w);
        }
        w_arr.finish();
        cid.cid_to_gid_map_predefined(Name(b"Identity"));
        cid.finish();
    }

    // 3. FontDescriptor.
    {
        let bb = face.bbox_1000;
        let mut flags = FontFlags::SYMBOLIC;
        if style == FontStyle::Italic {
            flags |= FontFlags::ITALIC;
        }
        let mut desc = pdf.font_descriptor(desc_ref);
        desc.name(Name(base_name));
        desc.flags(flags);
        desc.bbox(Rect::new(bb[0], bb[1], bb[2], bb[3]));
        desc.italic_angle(face.italic_angle);
        desc.ascent(face.ascender_1000);
        desc.descent(face.descender_1000);
        desc.cap_height(face.cap_height_1000);
        desc.stem_v(if style == FontStyle::Bold {
            120.0
        } else {
            80.0
        });
        desc.font_file2(font_file_ref);
        desc.finish();
    }

    // 4. Flate-compressed TrueType `/FontFile2` stream (`/Length1` = uncompressed byte length).
    let raw_ttf = style.ttf_bytes();
    let compressed_ttf = zlib_compress(raw_ttf)?;
    {
        let mut fs_stream = pdf.stream(font_file_ref, &compressed_ttf);
        fs_stream.filter(Filter::FlateDecode);
        fs_stream.pair(Name(b"Length1"), raw_ttf.len() as i32);
        fs_stream.finish();
    }

    // 5. Flate-compressed `/ToUnicode` CMap stream.
    let raw_cmap = fonts.build_tounicode_cmap(style);
    let compressed_cmap = zlib_compress(&raw_cmap)?;
    {
        let mut cmap_stream = pdf.stream(cmap_ref, &compressed_cmap);
        cmap_stream.filter(Filter::FlateDecode);
        cmap_stream.finish();
    }

    Ok(())
}

fn write_pdf_outlines(
    pdf: &mut Pdf,
    alloc: &mut Ref,
    headings: &[HeadingAnchor],
    body_page_offset: usize,
    page_refs: &[Ref],
) -> Ref {
    struct OutlineGroup {
        anchor_idx: usize,
        item_ref: Ref,
        children: Vec<(usize, Ref)>,
    }

    let outlines_ref = alloc.bump();
    let mut groups: Vec<OutlineGroup> = Vec::new();

    for (i, h) in headings.iter().enumerate() {
        if h.level == 1 || groups.is_empty() {
            groups.push(OutlineGroup {
                anchor_idx: i,
                item_ref: alloc.bump(),
                children: Vec::new(),
            });
        } else if let Some(parent) = groups.last_mut() {
            parent.children.push((i, alloc.bump()));
        }
    }

    if let (Some(first), Some(last)) = (groups.first(), groups.last()) {
        let mut root = pdf.outline(outlines_ref);
        root.first(first.item_ref);
        root.last(last.item_ref);
        root.count(headings.len() as i32);
        root.finish();
    }

    for (g_idx, grp) in groups.iter().enumerate() {
        let h = &headings[grp.anchor_idx];
        let title_label = h.display_label();
        let target_page_idx = (body_page_offset + h.body_page_idx).min(page_refs.len() - 1);

        let mut item = pdf.outline_item(grp.item_ref);
        item.title(TextStr(&title_label));
        item.parent(outlines_ref);
        if g_idx > 0 {
            item.prev(groups[g_idx - 1].item_ref);
        }
        if g_idx + 1 < groups.len() {
            item.next(groups[g_idx + 1].item_ref);
        }
        if let (Some(&(_, c_first)), Some(&(_, c_last))) =
            (grp.children.first(), grp.children.last())
        {
            item.first(c_first);
            item.last(c_last);
            item.count(grp.children.len() as i32);
        }
        item.dest().page(page_refs[target_page_idx]).xyz(
            MARGIN_LEFT_PT as f32,
            pdf_y((h.y_top_pt - 8.0).max(0.0)),
            None,
        );
        item.finish();

        for (c_idx, &(child_anchor_idx, child_ref)) in grp.children.iter().enumerate() {
            let ch = &headings[child_anchor_idx];
            let c_title = ch.display_label();
            let c_page_idx = (body_page_offset + ch.body_page_idx).min(page_refs.len() - 1);

            let mut c_item = pdf.outline_item(child_ref);
            c_item.title(TextStr(&c_title));
            c_item.parent(grp.item_ref);
            if c_idx > 0 {
                c_item.prev(grp.children[c_idx - 1].1);
            }
            if c_idx + 1 < grp.children.len() {
                c_item.next(grp.children[c_idx + 1].1);
            }
            c_item.dest().page(page_refs[c_page_idx]).xyz(
                MARGIN_LEFT_PT as f32,
                pdf_y((ch.y_top_pt - 8.0).max(0.0)),
                None,
            );
            c_item.finish();
        }
    }

    outlines_ref
}
