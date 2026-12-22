use ss2d_core::examples::acads_1c_project;

#[test]
fn renaming_a_material_updates_its_assignments() {
    let mut p = acads_1c_project();
    let old = p.materials[1].name.clone();
    let used = p.assignments.iter().filter(|a| a.material == old).count();
    assert!(used > 0);

    p.rename_material(1, "Soft clay").unwrap();
    p.validate().unwrap();
    let renamed = p.assignments.iter().filter(|a| a.material == "Soft clay");
    assert_eq!(renamed.count(), used);
}

#[test]
fn rejected_renames_leave_the_project_unchanged() {
    let mut p = acads_1c_project();
    let before = p.clone();
    let other = p.materials[0].name.clone();
    assert!(p.rename_material(1, &other).is_err());
    assert!(p.rename_material(1, "  ").is_err());
    assert!(p.rename_material(99, "X").is_err());
    assert_eq!(p, before);
}

#[test]
fn deleting_a_material_removes_its_assignments() {
    let mut p = acads_1c_project();
    let name = p.materials[1].name.clone();
    assert!(p.remove_material(1) > 0);
    assert!(p.assignments.iter().all(|a| a.material != name));
    p.validate().unwrap();
}

#[test]
fn duplicate_names_do_not_move_assignments_to_the_wrong_material() {
    let mut p = acads_1c_project();
    let assignments = p.assignments.clone();
    p.materials.push(p.materials[1].clone());
    let last = p.materials.len() - 1;

    p.rename_material(last, "New soil").unwrap();
    assert_eq!(p.assignments, assignments);

    p.materials[last].name = p.materials[1].name.clone();
    assert_eq!(p.remove_material(last), 0);
    assert_eq!(p.assignments, assignments);
}
