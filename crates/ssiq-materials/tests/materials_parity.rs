//! 1:1 numerical parity & verification tests for all 12 geotechnical/rock strength models in `ssiq-materials`.

use std::path::{Path, PathBuf};

use ssiq_core::examples::EXAMPLES;
use ssiq_core::{MaterialModel, MaterialSpec, Project};
use ssiq_materials::{
    build_materials, build_materials_from_specs, clip_friction, model_name, parameter_text,
    EvaluatedMaterial, StrengthContext, HOEK_BROWN_TABLE_LEN, MAX_FRICTION_ANGLE_DEG,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn assert_close(actual: f64, expected: f64, rtol: f64, atol: f64, label: &str) {
    let diff = (actual - expected).abs();
    let limit = atol + rtol * expected.abs();
    assert!(
        actual.is_finite() && expected.is_finite() && diff <= limit,
        "{label}: actual={actual:.12e}, expected={expected:.12e}, diff={diff:.3e} > limit={limit:.3e} (rtol={rtol:.1e}, atol={atol:.1e})"
    );
}

fn representative_specs() -> Vec<MaterialSpec> {
    vec![
        MaterialSpec {
            name: "MC_Rep".into(),
            model: MaterialModel::MohrCoulomb,
            c: 12.5,
            phi: 32.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "UD_Rep".into(),
            model: MaterialModel::Undrained,
            su: 42.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "UDG_Rep".into(),
            model: MaterialModel::UndrainedDepth,
            su_top: 18.4,
            su_bottom: 55.1,
            su_y_top: -7.0,
            su_y_bottom: -27.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "SH_Rep".into(),
            model: MaterialModel::Shansep,
            shansep_s: 0.25,
            shansep_m: 0.8,
            ocr: 3.0,
            shansep_su_min: 5.0,
            ocr_bottom: 1.2,
            ocr_y_top: 10.0,
            ocr_y_bottom: -5.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "HS_Rep".into(),
            model: MaterialModel::HardeningSoil,
            c: 8.0,
            phi: 34.0,
            hs_psi: 4.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "SS_Rep".into(),
            model: MaterialModel::Sanisand,
            ..Default::default()
        },
        MaterialSpec {
            name: "PL_Rep".into(),
            model: MaterialModel::PowerLaw,
            coefficient: 0.3,
            exponent: 0.7,
            reference_pressure: 100.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "PC_Rep".into(),
            model: MaterialModel::PowerCurve,
            pc_a: 2.0,
            pc_b: 0.7,
            pc_c: 3.0,
            pc_d: 10.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "BB_Rep".into(),
            model: MaterialModel::BartonBandis,
            bb_phir: 28.0,
            bb_jrc: 12.0,
            bb_jcs: 60_000.0,
            bb_l0: 0.1,
            bb_ln: 1.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "CN_Rep".into(),
            model: MaterialModel::CniRockMass,
            cni_sigma_c: 8_000.0,
            cni_a: 0.5,
            cni_n: 0.7,
            cni_t: 80.0,
            ..Default::default()
        },
        MaterialSpec {
            name: "HB_Rep".into(),
            model: MaterialModel::HoekBrown,
            sigma_ci: 25_000.0,
            gsi: 50.0,
            mi: 10.0,
            d: 0.2,
            ..Default::default()
        },
        MaterialSpec {
            name: "HBD_Rep".into(),
            model: MaterialModel::HoekBrownDirect,
            sigma_ci: 20_000.0,
            hb_mb: 1.4,
            hb_s: 0.002,
            hb_a: 0.51,
            ..Default::default()
        },
    ]
}

fn log_sweep(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    let l0 = lo.ln();
    let l1 = hi.ln();
    (0..n)
        .map(|i| {
            let t = (i as f64) / ((n - 1) as f64);
            (l0 + t * (l1 - l0)).exp()
        })
        .collect()
}

#[test]
fn all_12_catalogue_models_compile_validate_and_evaluate() {
    assert_eq!(MaterialModel::ALL.len(), 12);
    for model in MaterialModel::ALL {
        let spec = MaterialSpec {
            name: format!("Mat_{}", model.key()),
            model,
            use_sat: true,
            gamma: 18.5,
            gamma_sat: 20.5,
            ..Default::default()
        };
        assert_eq!(model_name(model.key()), model.display_name());
        assert!(!parameter_text(&spec).is_empty());

        let mat = EvaluatedMaterial::from_spec(spec.clone()).expect("default spec valid");
        assert_eq!(mat.gamma_sat_eff, 20.5);
        assert_eq!(mat.nonlinear, model.is_nonlinear());
        assert_eq!(mat.total_stress, model.is_total_stress());
        if matches!(model, MaterialModel::Undrained | MaterialModel::UndrainedDepth) {
            assert!(!mat.uses_water);
        } else {
            assert!(mat.uses_water);
        }

        let stresses = [0.0, 50.0, 500.0];
        let elevations = [0.0, -0.5, -1.0];
        let (cs, tps) = mat
            .evaluate_batch(&stresses, Some(&stresses), Some(&elevations))
            .expect("batch evaluation succeeds");
        assert_eq!(cs.len(), 3);
        assert_eq!(tps.len(), 3);
        for (&c, &tp) in cs.iter().zip(tps.iter()) {
            assert!(c.is_finite() && c >= 0.0, "{model}: c={c}");
            assert!(tp.is_finite() && tp >= 0.0, "{model}: tp={tp}");
        }
    }
}

#[test]
fn tangent_consistency_across_stress_sweep_all_12_models() {
    let stresses = log_sweep(1e-3, 5000.0, 64);
    let mut specs = representative_specs();
    // Also include fractured zero-cohesion HBD (s = 0) across the full [1e-3 .. 5000] sweep
    specs.push(MaterialSpec {
        name: "HBD_s0".into(),
        model: MaterialModel::HoekBrownDirect,
        sigma_ci: 10_000.0,
        hb_mb: 1.0,
        hb_s: 0.0,
        hb_a: 0.5,
        ..Default::default()
    });

    for spec in specs {
        let model = spec.model;
        let mat = EvaluatedMaterial::from_spec(spec).expect("valid representative spec");
        let rtol = 1e-6;
        for &sn in &stresses {
            let ctx = StrengthContext::at_slice(sn, 120.0, -8.0);
            let inst = mat.try_evaluate(ctx).expect("valid slice context");
            let tau = mat.try_tau(ctx).expect("valid slice context");
            assert!(inst.c >= 0.0, "{model} at sn={sn}: negative c={}", inst.c);
            assert!(
                inst.tan_phi >= 0.0,
                "{model} at sn={sn}: negative tan_phi={}",
                inst.tan_phi
            );
            assert_close(
                inst.shear_at(sn),
                tau,
                rtol,
                1e-12,
                &format!("tangent consistency {} ({model}) at sn={sn}", mat.spec.name),
            );
        }
    }
}

#[test]
fn central_finite_difference_derivative_matches_tan_phi() {
    for spec in representative_specs() {
        let model = spec.model;
        let mat = EvaluatedMaterial::from_spec(spec).expect("valid spec");

        match model {
            MaterialModel::PowerLaw => {
                // Python test_2026.py + brief requirement: rtol = 1e-5 across sweep
                for &sn in &[0.01_f64, 1.0, 10.0, 100.0, 1000.0, 5000.0] {
                    let h = 1e-4 * sn.max(1.0);
                    let inst = mat.evaluate(StrengthContext::new(sn));
                    let tau_hi = mat.tau(StrengthContext::new(sn + h));
                    let tau_lo = mat.tau(StrengthContext::new(sn - h));
                    let fd = (tau_hi - tau_lo) / (2.0 * h);
                    assert_close(fd, inst.tan_phi, 1e-5, 1e-10, "PL central FD");
                }
            }
            MaterialModel::MohrCoulomb
            | MaterialModel::HardeningSoil
            | MaterialModel::Undrained
            | MaterialModel::UndrainedDepth
            | MaterialModel::Shansep => {
                for &sn in &[1.0, 40.0, 150.0, 600.0, 2500.0] {
                    let h = 1e-3;
                    let inst = mat.evaluate(StrengthContext::at_slice(sn, 100.0, -10.0));
                    let tau_hi = mat.tau(StrengthContext::at_slice(sn + h, 100.0, -10.0));
                    let tau_lo = mat.tau(StrengthContext::at_slice(sn - h, 100.0, -10.0));
                    let fd = (tau_hi - tau_lo) / (2.0 * h);
                    assert_close(
                        fd,
                        inst.tan_phi,
                        1e-9,
                        1e-12,
                        &format!("{model} linear/total-stress FD"),
                    );
                }
            }
            MaterialModel::PowerCurve
            | MaterialModel::BartonBandis
            | MaterialModel::CniRockMass
            | MaterialModel::Sanisand => {
                // Python test_feedback.py::test_tangent_strength_matches_envelope (away from 70° cap)
                for &sn in &[40.0, 150.0, 600.0, 1500.0, 4000.0] {
                    let h = 1e-3;
                    let inst = mat.evaluate(StrengthContext::new(sn));
                    let tau_hi = mat.tau(StrengthContext::new(sn + h));
                    let tau_lo = mat.tau(StrengthContext::new(sn - h));
                    let fd = (tau_hi - tau_lo) / (2.0 * h);
                    assert_close(
                        fd,
                        inst.tan_phi,
                        2e-3,
                        1e-8,
                        &format!("{model} curved FD at sn={sn}"),
                    );
                }
            }
            MaterialModel::HoekBrown | MaterialModel::HoekBrownDirect => {
                // On the 499-point piecewise-linear Balmer table, check interior points away from 70° cap
                let cap = MAX_FRICTION_ANGLE_DEG.to_radians().tan();
                for &sn in &[100.0, 250.0, 600.0, 1500.0, 4000.0] {
                    let inst = mat.evaluate(StrengthContext::new(sn));
                    if inst.tan_phi < cap - 1e-6 {
                        let h = 1e-3;
                        let tau_hi = mat.tau(StrengthContext::new(sn + h));
                        let tau_lo = mat.tau(StrengthContext::new(sn - h));
                        let fd = (tau_hi - tau_lo) / (2.0 * h);
                        assert_close(
                            fd,
                            inst.tan_phi,
                            2e-3,
                            1e-8,
                            &format!("{model} Balmer table FD at sn={sn}"),
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn borges_cardoso_case2_udg_exact_elevation_benchmarks() {
    let path = repo_root()
        .join("tests")
        .join("data")
        .join("borges_cardoso_case2.slp.json");
    let project = Project::load(&path).expect("load borges_cardoso_case2.slp.json");
    let mats = build_materials(&project).expect("build_materials for Borges Case 2");

    assert_eq!(mats.len(), 5);
    let clay3 = &mats["Clay 3"];
    let clay4 = &mats["Clay 4"];
    assert!(clay3.total_stress && !clay3.uses_water && clay3.uses_elevation);
    assert!(clay4.total_stress && !clay4.uses_water && clay4.uses_elevation);

    let cases = [
        (-4.5, 16.0),
        (-5.75, 17.2),
        (-7.0, 18.4),
        (-12.0, 27.575),
        (-27.0, 55.1),
    ];
    for (elev, expected_su) in cases {
        let mat = if elev >= -7.0 { clay3 } else { clay4 };
        let ctx = StrengthContext::new(100.0).with_elevation(elev);
        let inst = mat.try_evaluate(ctx).expect("elevation provided");
        assert_close(inst.c, expected_su, 0.0, 1e-10, "Borges Case 2 UDG su(y)");
        assert_eq!(inst.tan_phi, 0.0);
        assert_close(mat.tau(ctx), expected_su, 0.0, 1e-10, "Borges Case 2 UDG tau(y)");
    }

    // Clamping outside [y_bottom, y_top]
    assert_close(
        clay3
            .try_evaluate(StrengthContext::new(50.0).with_elevation(2.0))
            .unwrap()
            .c,
        16.0,
        0.0,
        1e-12,
        "UDG clamp above y_top",
    );
    assert_close(
        clay4
            .try_evaluate(StrengthContext::new(50.0).with_elevation(-40.0))
            .unwrap()
            .c,
        55.1,
        0.0,
        1e-12,
        "UDG clamp below y_bottom",
    );

    // Missing elevation_y must be rejected in strict try_evaluate
    let err = clay4
        .try_evaluate(StrengthContext::new(100.0))
        .expect_err("missing elevation must error");
    assert!(err.to_string().contains("elevation"));
}

#[test]
fn barton_bandis_scale_effect_jcs_residual_clamp_and_70_deg_cap() {
    // 1. Exact formula & scale correction (test_feedback.py::test_barton_bandis_formula_and_scale_effect)
    let small = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "BB_Lab".into(),
        model: MaterialModel::BartonBandis,
        gamma: 26.0,
        bb_phir: 25.0,
        bb_jrc: 10.0,
        bb_jcs: 50_000.0,
        bb_l0: 0.1,
        bb_ln: 0.1,
        ..Default::default()
    })
    .unwrap();
    let s = 500.0;
    let expected = s * (25.0 + 10.0 * (50_000.0_f64 / s).log10()).to_radians().tan();
    assert_close(
        small.tau(StrengthContext::new(s)),
        expected,
        1e-12,
        1e-12,
        "BB lab formula",
    );

    let big = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "BB_Field".into(),
        model: MaterialModel::BartonBandis,
        gamma: 26.0,
        bb_phir: 25.0,
        bb_jrc: 10.0,
        bb_jcs: 50_000.0,
        bb_l0: 0.1,
        bb_ln: 2.0,
        ..Default::default()
    })
    .unwrap();
    let (jrc_n, jcs_n) = big.barton_bandis_scaled().unwrap();
    assert_close(jrc_n, 10.0 * 20.0_f64.powf(-0.2), 1e-12, 1e-12, "JRCn");
    assert_close(jcs_n, 50_000.0 * 20.0_f64.powf(-0.3), 1e-12, 1e-12, "JCSn");
    assert!(big.tau(StrengthContext::new(s)) < small.tau(StrengthContext::new(s)));

    // 2. Low-stress 70° cap
    let low_inst = small.evaluate(StrengthContext::new(1e-3));
    assert_close(low_inst.phi_deg(), 70.0, 1e-12, 1e-12, "BB 70 deg cap");
    assert_close(low_inst.c, 0.0, 0.0, 1e-12, "BB low-stress c=0");

    // 3. High-stress residual clamp for sigma'_n >= JCSn (test_lem.py::test_barton_bandis_never_drops_below_residual_above_jcs)
    let joint = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "Joint".into(),
        model: MaterialModel::BartonBandis,
        gamma: 24.0,
        bb_phir: 25.0,
        bb_jrc: 15.0,
        bb_jcs: 500.0,
        bb_l0: 0.1,
        bb_ln: 0.1,
        ..Default::default()
    })
    .unwrap();
    let tan_r = 25.0_f64.to_radians().tan();
    for &sn in &[500.0, 1000.0, 5000.0, 30_000.0] {
        let ctx = StrengthContext::new(sn);
        let inst = joint.evaluate(ctx);
        assert_close(inst.c, 0.0, 0.0, 1e-10, "BB sn>=JCSn c==0");
        assert_close(inst.tan_phi, tan_r, 1e-10, 0.0, "BB sn>=JCSn tan_phi==tan_r");
        assert_close(joint.tau(ctx), sn * tan_r, 1e-10, 0.0, "BB sn>=JCSn tau");
    }
}

#[test]
fn ud_and_power_law_b1_equivalence_to_mohr_coulomb() {
    // 1. UD(su = 30) == MC(c = 30, phi = 0, use_water = false)
    let ud = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "UD".into(),
        model: MaterialModel::Undrained,
        su: 30.0,
        ..Default::default()
    })
    .unwrap();
    let mc_phi0 = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "MC0".into(),
        model: MaterialModel::MohrCoulomb,
        c: 30.0,
        phi: 0.0,
        use_water: false,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(ud.uses_water, mc_phi0.uses_water);
    for &sn in &[0.0, 10.0, 250.0, 5000.0] {
        let ctx = StrengthContext::new(sn);
        let i_ud = ud.evaluate(ctx);
        let i_mc = mc_phi0.evaluate(ctx);
        assert_close(i_ud.c, i_mc.c, 1e-6, 1e-12, "UD vs MC c");
        assert_close(i_ud.tan_phi, i_mc.tan_phi, 1e-6, 1e-12, "UD vs MC tan_phi");
        assert_close(ud.tau(ctx), mc_phi0.tau(ctx), 1e-6, 1e-12, "UD vs MC tau");
    }

    // 2. PL(a = 0.3, pa = 100, b = 1.0) == MC(c = 30, phi = atan(0.3))
    let pl_b1 = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "PL1".into(),
        model: MaterialModel::PowerLaw,
        coefficient: 0.3,
        exponent: 1.0,
        reference_pressure: 100.0,
        ..Default::default()
    })
    .unwrap();
    let mc_lin = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "MCLin".into(),
        model: MaterialModel::MohrCoulomb,
        c: 30.0,
        phi: 0.3_f64.atan().to_degrees(),
        ..Default::default()
    })
    .unwrap();
    for &sn in &[0.0, 1e-3, 25.0, 500.0, 5000.0] {
        let ctx = StrengthContext::new(sn);
        let i_pl = pl_b1.evaluate(ctx);
        let i_mc = mc_lin.evaluate(ctx);
        assert_close(i_pl.c, i_mc.c, 1e-6, 1e-10, "PL(b=1) vs MC c");
        assert_close(i_pl.tan_phi, i_mc.tan_phi, 1e-6, 1e-12, "PL(b=1) vs MC tan_phi");
        assert_close(pl_b1.tau(ctx), mc_lin.tau(ctx), 1e-6, 1e-10, "PL(b=1) vs MC tau");
    }
}

#[test]
fn shansep_additive_intercept_constant_and_depth_varying_ocr() {
    // 1. Additive intercept A (test_shansep.py::test_additive_intercept_at_zero_low_and_high_stress)
    for &a in &[0.0, 5.0, 100.0] {
        let clay = EvaluatedMaterial::from_spec(MaterialSpec {
            name: "Clay".into(),
            model: MaterialModel::Shansep,
            gamma: 18.0,
            shansep_s: 0.25,
            shansep_m: 0.8,
            ocr: 2.0,
            shansep_su_min: a,
            ..Default::default()
        })
        .unwrap();
        assert!(clay.total_stress && clay.uses_vertical_stress && !clay.uses_elevation);
        assert!(clay.uses_water, "SHANSEP retains use_water for sigma'_v calculation");

        let verticals = [-10.0, 0.0, 4.0, 100.0];
        let expected = [
            a,
            a,
            a + 1.741_101_126_592_248_2,
            a + 43.527_528_164_806_206,
        ];
        for (&sv, &exp) in verticals.iter().zip(expected.iter()) {
            assert_close(
                clay.shansep_su_at(sv, None).unwrap(),
                exp,
                1e-12,
                1e-12,
                "SHANSEP additive su",
            );
            for &sn in &[0.0, 10.0, 1000.0] {
                let ctx = StrengthContext::new(sn).with_sigma_v(sv);
                let inst = clay.try_evaluate(ctx).unwrap();
                assert_close(inst.c, exp, 1e-12, 1e-12, "SHANSEP evaluate c");
                assert_eq!(inst.tan_phi, 0.0);
            }
        }
    }

    // 2. GeoStudio hand-calculation checks (test_shansep.py::test_geostudio_reference_hand_calculations)
    let gs_clay = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "GS_Clay".into(),
        model: MaterialModel::Shansep,
        gamma: 18.0,
        shansep_s: 0.3,
        shansep_m: 0.8,
        ocr: 1.0,
        shansep_su_min: 0.0,
        ..Default::default()
    })
    .unwrap();
    assert_close(gs_clay.shansep_su_at(18.0, None).unwrap(), 5.4, 1e-12, 1e-12, "GS eq 3");
    assert_close(
        gs_clay.shansep_su_at(18.0 * 10.0 - 9.807 * 9.0, None).unwrap(),
        27.5211,
        1e-12,
        1e-12,
        "GS eq 6",
    );
    assert!(
        gs_clay
            .try_evaluate(StrengthContext::new(100.0))
            .unwrap_err()
            .to_string()
            .contains("effective vertical stress sigma_v")
    );

    // 3. Elevation-varying OCR profile (test_staged_loading.py::test_ocr_profile_is_linear_between_the_elevations_and_constant_outside)
    let prof = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "Crust".into(),
        model: MaterialModel::Shansep,
        gamma: 17.0,
        shansep_s: 0.22,
        shansep_m: 0.8,
        ocr: 4.0,
        ocr_bottom: 1.0,
        ocr_y_top: 10.0,
        ocr_y_bottom: 0.0,
        shansep_su_min: 0.0,
        ..Default::default()
    })
    .unwrap();
    assert!(prof.uses_elevation && prof.uses_vertical_stress);
    for (y, exp_ocr) in [(12.0, 4.0), (10.0, 4.0), (5.0, 2.5), (0.0, 1.0), (-3.0, 1.0)] {
        assert_close(
            prof.shansep_ocr_at(Some(y)).unwrap(),
            exp_ocr,
            1e-12,
            1e-12,
            "OCR profile",
        );
    }
    let inst_mid = prof
        .try_evaluate(StrengthContext::at_slice(0.0, 50.0, 5.0))
        .unwrap();
    assert_close(
        inst_mid.c,
        0.22 * 50.0 * 2.5_f64.powf(0.8),
        1e-12,
        1e-12,
        "OCR profile su at y=5",
    );
    assert!(
        prof.try_evaluate(StrengthContext::new(0.0).with_sigma_v(50.0))
            .unwrap_err()
            .to_string()
            .contains("base elevation")
    );
}

#[test]
fn hoek_brown_generalized_and_direct_balmer_table_parity() {
    let hb = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "Kaya".into(),
        model: MaterialModel::HoekBrown,
        gamma: 25.0,
        sigma_ci: 50_000.0,
        gsi: 60.0,
        mi: 10.0,
        d: 0.0,
        ..Default::default()
    })
    .unwrap();
    let (mb, s, a) = hb.hoek_brown_params().unwrap();
    assert_close(mb, 10.0 * (-40.0_f64 / 28.0).exp(), 1e-12, 1e-12, "HB mb");
    assert_close(s, (-40.0_f64 / 9.0).exp(), 1e-12, 1e-12, "HB s");
    assert_close(
        a,
        0.5 + ((-4.0_f64).exp() - (-20.0_f64 / 3.0).exp()) / 6.0,
        1e-12,
        1e-12,
        "HB a",
    );
    assert_eq!(hb.hoek_brown_table().unwrap().sn_table().len(), HOEK_BROWN_TABLE_LEN);

    // Decreasing instantaneous friction angle with normal stress
    let phis: Vec<f64> = [0.0, 100.0, 500.0, 2000.0]
        .into_iter()
        .map(|sn| hb.evaluate(StrengthContext::new(sn)).phi_deg())
        .collect();
    assert!(phis.windows(2).all(|w| w[1] < w[0]), "phis={phis:?}");

    // Direct Hoek-Brown with same (mb, s, a) matches Generalized Hoek-Brown bit-for-bit
    let hbd = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "Direct".into(),
        model: MaterialModel::HoekBrownDirect,
        gamma: 25.0,
        sigma_ci: 50_000.0,
        hb_mb: mb,
        hb_s: s,
        hb_a: a,
        ..Default::default()
    })
    .unwrap();
    for &sn in &[1e-3, 10.0, 100.0, 1000.0, 10_000.0] {
        let ctx = StrengthContext::new(sn);
        assert_eq!(hbd.tau(ctx), hb.tau(ctx));
        assert_eq!(hbd.evaluate(ctx), hb.evaluate(ctx));
        assert_close(
            hb.tau(ctx),
            hb.hoek_brown_table().unwrap().tau_interpolated(sn),
            1e-3,
            1e-8,
            "HB Newton-Balmer vs 499-pt linear table",
        );
    }

    // 70° cap & extended 2*sigma_ci confinement table (test_lem.py::test_hoek_brown_capped_phi_and_extended_confinement)
    let cap = MAX_FRICTION_ANGLE_DEG.to_radians().tan();
    let hb_low = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "Weak".into(),
        model: MaterialModel::HoekBrown,
        gamma: 22.0,
        sigma_ci: 10_000.0,
        gsi: 15.0,
        mi: 10.0,
        d: 0.7,
        ..Default::default()
    })
    .unwrap();
    let hbd_s0 = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "Fractured".into(),
        model: MaterialModel::HoekBrownDirect,
        gamma: 22.0,
        sigma_ci: 10_000.0,
        hb_mb: 1.0,
        hb_s: 0.0,
        hb_a: 0.5,
        ..Default::default()
    })
    .unwrap();
    for m in [&hb_low, &hbd_s0] {
        assert!(m.hoek_brown_table().unwrap().sn_max() > 15_000.0);
        for &sn in &[0.0, 10.0, 500.0, 15_000.0] {
            let inst = m.evaluate(StrengthContext::new(sn));
            assert!(inst.tan_phi <= cap + 1e-12);
            assert!(inst.c >= 0.0);
        }
    }
}

#[test]
fn cni_power_curve_hardening_soil_and_sanisand_exact_formulas() {
    // CNI Rock Mass (test_feedback.py::test_cni_and_power_curve_formulas)
    let cni = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "CNI".into(),
        model: MaterialModel::CniRockMass,
        gamma: 26.0,
        cni_sigma_c: 10_000.0,
        cni_a: 0.6,
        cni_n: 0.75,
        cni_t: 100.0,
        ..Default::default()
    })
    .unwrap();
    assert_close(
        cni.tau(StrengthContext::new(200.0)),
        0.6 * 10_000.0 * (300.0_f64 / 10_000.0).powf(0.75),
        1e-12,
        1e-12,
        "CNI tau(200)",
    );

    // Power Curve
    let pc = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "PC".into(),
        model: MaterialModel::PowerCurve,
        gamma: 20.0,
        pc_a: 1.5,
        pc_b: 0.8,
        pc_c: 4.0,
        pc_d: 5.0,
        ..Default::default()
    })
    .unwrap();
    assert_close(
        pc.tau(StrengthContext::new(95.0)),
        1.5 * 100.0_f64.powf(0.8) + 4.0,
        1e-12,
        1e-12,
        "PowerCurve tau(95)",
    );

    // Hardening Soil stiffness metadata & MC failure envelope + negative normal tension cutoff
    let hs = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "HS".into(),
        model: MaterialModel::HardeningSoil,
        c: 10.0,
        phi: 30.0,
        hs_psi: 5.0,
        hs_e50: 25_000.0,
        hs_eoed: 24_000.0,
        hs_eur: 75_000.0,
        hs_m: 0.55,
        hs_pref: 100.0,
        hs_rf: 0.9,
        ..Default::default()
    })
    .unwrap();
    let stiff = hs.hardening_soil_stiffness().unwrap();
    assert_eq!(stiff.psi_deg, 5.0);
    assert_eq!(stiff.e50_ref, 25_000.0);
    assert_eq!(stiff.eur_ref, 75_000.0);
    assert_close(
        hs.tau(StrengthContext::new(-25.0)),
        10.0,
        1e-12,
        1e-12,
        "HS negative sigma_n tension cutoff",
    );

    // SANISAND dense vs loose state parameter behavior
    let dense = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "DenseSand".into(),
        model: MaterialModel::Sanisand,
        ss_e: 0.65,
        ..Default::default()
    })
    .unwrap();
    let loose = EvaluatedMaterial::from_spec(MaterialSpec {
        name: "LooseSand".into(),
        model: MaterialModel::Sanisand,
        ss_e: 0.92,
        ..Default::default()
    })
    .unwrap();
    let phi_dense_low = dense.sanisand_friction_angle_deg(50.0).unwrap();
    let phi_dense_high = dense.sanisand_friction_angle_deg(1000.0).unwrap();
    let phi_loose_low = loose.sanisand_friction_angle_deg(50.0).unwrap();
    assert!(phi_dense_low > phi_loose_low);
    assert!(phi_dense_low > phi_dense_high);
    assert!(phi_dense_low <= 50.0 && phi_loose_low >= 1.0);
}

#[test]
fn build_materials_across_all_bundled_examples_and_test_datasets() {
    let root = repo_root();

    // 1. All 10 bundled Rust ACADS presets
    for &(title, factory) in EXAMPLES {
        let project = factory();
        let mats = build_materials(&project)
            .unwrap_or_else(|e| panic!("preset '{title}' failed build_materials: {e}"));
        assert!(!mats.is_empty(), "preset '{title}' has no materials");
        for (_, m) in &mats {
            let inst = m.evaluate(StrengthContext::at_slice(100.0, 100.0, 0.0));
            assert!(inst.c.is_finite() && inst.tan_phi.is_finite());
        }
    }

    // 2. All examples/*.slp.json files
    let examples_dir = root.join("examples");
    let mut example_count = 0;
    for entry in std::fs::read_dir(&examples_dir).expect("read examples/") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) == Some("json") {
            let project = Project::load(&path)
                .unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
            let mats = build_materials(&project)
                .unwrap_or_else(|e| panic!("build_materials {}: {e}", path.display()));
            assert!(!mats.is_empty());
            example_count += 1;
        }
    }
    assert_eq!(example_count, 10);

    // 3. All tests/data/*.slp.json files (incl. Borges Case 2, Arai & Tagyo, layered_water_table, v1_layered)
    let data_dir = root.join("tests").join("data");
    let mut data_count = 0;
    for entry in std::fs::read_dir(&data_dir).expect("read tests/data/") {
        let path = entry.unwrap().path();
        if path.file_name().and_then(|s| s.to_str()).is_some_and(|n| n.ends_with(".slp.json")) {
            let project = Project::load(&path)
                .unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
            let mats = build_materials(&project)
                .unwrap_or_else(|e| panic!("build_materials {}: {e}", path.display()));
            assert!(!mats.is_empty());
            data_count += 1;
        }
    }
    assert_eq!(data_count, 5);
}

#[test]
fn invalid_parameters_and_nan_propagation_guards() {
    // Reject invalid model bounds
    let bad_cases = [
        MaterialSpec {
            model: MaterialModel::MohrCoulomb,
            phi: 90.0,
            ..Default::default()
        },
        MaterialSpec {
            model: MaterialModel::HoekBrown,
            d: 2.0,
            ..Default::default()
        },
        MaterialSpec {
            model: MaterialModel::PowerLaw,
            exponent: 1.2,
            ..Default::default()
        },
        MaterialSpec {
            model: MaterialModel::UndrainedDepth,
            su_y_top: -5.0,
            su_y_bottom: -5.0,
            ..Default::default()
        },
        MaterialSpec {
            model: MaterialModel::HardeningSoil,
            phi: 25.0,
            hs_psi: 30.0,
            ..Default::default()
        },
        MaterialSpec {
            model: MaterialModel::BartonBandis,
            bb_jcs: f64::NAN,
            ..Default::default()
        },
    ];
    for bad in bad_cases {
        assert!(EvaluatedMaterial::from_spec(bad).is_err());
    }

    // Reject empty or duplicate material names in build_materials_from_specs
    assert!(build_materials_from_specs(&[]).is_err());
    let dup = vec![MaterialSpec::default(), MaterialSpec::default()];
    assert!(build_materials_from_specs(&dup).is_err());

    // Propagate NaN in runtime evaluation & clip_friction rather than silently returning 0.0
    let clipped_nan = clip_friction(f64::NAN, 0.5, 10.0, 70.0);
    assert!(clipped_nan.c.is_nan() && clipped_nan.tan_phi.is_nan());
    for spec in representative_specs() {
        let mat = EvaluatedMaterial::from_spec(spec).unwrap();
        let inst = mat.evaluate(StrengthContext::at_slice(f64::NAN, 100.0, 0.0));
        assert!(inst.c.is_nan() && inst.tan_phi.is_nan());
    }
}
