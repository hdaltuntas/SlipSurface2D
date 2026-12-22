use ss2d_batch::run_batch;
use ss2d_core::{examples::acads_2b_project, FixedCircle};

#[test]
fn exit_code_reports_whether_any_method_gave_a_factor_of_safety() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project.slp.json");
    let pdf = dir.path().join("report.pdf");

    let mut p = acads_2b_project();
    p.save(&path).unwrap();
    assert_eq!(run_batch(&path, None), 0);

    // A circle far outside the model: every method fails
    p.surfaces.user_circle = Some(FixedCircle::new(1.0e4, 1.0e4, 5.0));
    p.save(&path).unwrap();
    assert_eq!(run_batch(&path, Some(&pdf)), 1);
    assert!(!pdf.exists());
}
