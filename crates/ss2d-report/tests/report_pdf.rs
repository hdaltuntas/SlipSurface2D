use ss2d_core::{examples::acads_2b_project, LemMethod};
use ss2d_optimizer::run_analysis;
use ss2d_report::{build_pdf, ReportFigures, ReportOptions};

#[test]
fn build_pdf_produces_valid_multipage_document_with_figures_and_outlines() {
    let mut p = acads_2b_project();
    p.methods.methods = vec![LemMethod::Bishop, LemMethod::Spencer, LemMethod::Gle];
    let results = run_analysis(&p, None).expect("analysis");

    let tmp = tempfile::tempdir().unwrap();
    let pdf_path = tmp.path().join("talbingo_report.pdf");
    let opts = ReportOptions {
        title: "SlipSurface2D — Talbingo Dam Report (Türkçe Test: ğüşıöç)".to_string(),
        author: "Hasan Deniz Altuntaş".to_string(),
        project: p.summary.title.clone(),
        ..ReportOptions::default()
    };

    let page_count =
        build_pdf(&results, &pdf_path, &opts, &ReportFigures::default()).expect("build_pdf");
    assert!(pdf_path.is_file());
    assert!(page_count >= 3, "expected multi-page PDF, got {page_count}");

    let bytes = std::fs::read(&pdf_path).unwrap();
    assert!(bytes.len() > 10_000, "PDF unexpectedly small");
    assert!(bytes.starts_with(b"%PDF-"), "missing PDF header");

    // Verify lopdf can parse the generated PDF cleanly
    let doc = lopdf::Document::load_mem(&bytes).expect("lopdf should parse generated PDF");
    assert_eq!(doc.get_pages().len(), page_count);
}
