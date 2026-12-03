use super::simulated::Simulated;
use super::*;

#[test]
fn approved_dots_reach_the_correct_pins_on_each_family() {
    for (model, w, h, x, y, expected_pin, expected_row) in
        [(PT, 283, 85, 20, 77, 98, 6), (QL, 343, 472, 19, 39, 310, 4)]
    {
        let mut mask = Mask::blank(w, h);
        mask.dpi = model.dpi;
        mask.rect(x, y, 1, 1, true);
        let job = Job {
            print_mode: Default::default(),
            model,
            mask: &mask,
            copies: 2,
            experimental: true,
            density: 1,
            offset: Default::default(),
            media: Media::Continuous,
        };
        let layout = Layout::for_job(&job).unwrap();
        let (prefix, header): (usize, &[u8]) = if model == PT {
            (100, b"\x1b@\x1bia\x01\x1biz\x0e\x01\x0c\x00\xff\x00\x00\x00\x00\x00\x1biM\x40\x1biA\x01\x1biK\x08\x1bid\x0e\x00M\x00G\x10\x00")
        } else {
            (400, b"\x1b@\x1bia\x01\x1bi!\x00\x1biz\x0e\x0a\x1d\x00\x92\x01\x00\x00\x00\x00\x1biM\x40\x1biA\x01\x1biK\x08\x1bid\x23\x00g\x00\x5a")
        };
        let page = layout.page(
            &job,
            if model == PT { 1 } else { 0x0a },
            &layout.image(&job),
        );
        assert!(page[..prefix].iter().all(|&byte| byte == 0));
        assert_eq!(&page[prefix..prefix + header.len()], header);
        assert_eq!(page.last(), Some(&0x1a));
        let mut wire = Simulated::new(model);
        crate::device::validate(&job).unwrap();
        run(&mut wire, model, &job, None, None, crate::device::local_day).unwrap();
        assert_eq!(wire.pages, 2);
        {
            let page = &wire.last_page;
            assert_eq!(page.iter().map(|b| b.count_ones()).sum::<u32>(), 1);
            let pos = expected_row * (model.head_dots / 8) + expected_pin / 8;
            assert_eq!(page[pos as usize], 0x80 >> (expected_pin % 8));
            assert_eq!(*page, job.image().unwrap().bits);
        }
    }
}

#[test]
fn raster_rows_preserve_every_frozen_dot_and_add_no_ink() {
    // The fixture sizes are 12 mm PT tape and 29 mm QL tape. Decode the received
    // pins back into canvas coordinates, including all four printable edges.
    for (model, w, h, first_pin, last_pin, edge, first_row, rows) in [
        (PT, 283, 85, 29, 98, 7, 14, 255),
        (QL, 343, 472, 6, 311, 18, 35, 402),
    ] {
        let mut frozen = Mask::blank(w, h);
        frozen.dpi = model.dpi;
        for row in 0..rows {
            for offset in 0..=last_pin - first_pin {
                let across = edge + offset;
                let along = first_row + row;
                let (x, y) = if model == PT {
                    (along, h - 1 - across)
                } else {
                    (across, along)
                };
                if (x + 3 * y) % 7 < 3 {
                    frozen.rect(x as i32, y as i32, 1, 1, true);
                }
            }
        }
        let job = Job {
            print_mode: Default::default(),
            model,
            mask: &frozen,
            copies: 1,
            experimental: true,
            density: 1,
            offset: Default::default(),
            media: Media::Continuous,
        };
        let mut receiver = Simulated::new(model);
        run(
            &mut receiver,
            model,
            &job,
            None,
            None,
            crate::device::local_day,
        )
        .unwrap();
        assert_eq!(
            receiver.last_page.len(),
            (model.head_dots * rows / 8) as usize
        );
        let mut decoded = Mask::blank(w, h);
        decoded.dpi = model.dpi;
        for row in 0..rows {
            for pin in 0..model.head_dots {
                let bit = row * model.head_dots + pin;
                if receiver.last_page[(bit / 8) as usize] & (0x80 >> (bit % 8)) == 0 {
                    continue;
                }
                assert!(
                    (first_pin..=last_pin).contains(&pin),
                    "unexpected ink outside the tape"
                );
                let across = edge + last_pin - pin;
                let along = first_row + row;
                let (x, y) = if model == PT {
                    (along, h - 1 - across)
                } else {
                    (across, along)
                };
                decoded.rect(x as i32, y as i32, 1, 1, true);
            }
        }
        assert_eq!(frozen, decoded);
    }
}

#[test]
fn wrong_identity_width_type_and_margin_fail_before_printing() {
    let mut mask = Mask::blank(343, 496);
    let job = Job {
        print_mode: Default::default(),
        model: QL,
        mask: &mask,
        copies: 1,
        experimental: true,
        density: 1,
        offset: Default::default(),
        media: Media::Gap,
    };
    let mut wire = Simulated::new(QL);
    assert!(
        !run(&mut wire, PT, &job, None, None, crate::device::local_day)
            .unwrap_err()
            .uncertain
    );
    wire.model = PT;
    assert!(
        !run(&mut wire, QL, &job, None, None, crate::device::local_day)
            .unwrap_err()
            .uncertain
    );
    wire.model = QL;
    assert!(
        !run(&mut wire, QL, &job, None, None, crate::device::local_day)
            .unwrap_err()
            .uncertain
    );
    wire.length = 42;
    assert!(
        !run(&mut wire, QL, &job, None, None, crate::device::local_day)
            .unwrap_err()
            .uncertain
    );
    wire.kind = 0x4b;
    wire.width = 38;
    assert!(
        !run(&mut wire, QL, &job, None, None, crate::device::local_day)
            .unwrap_err()
            .uncertain
    );
    assert!(wire.pages == 0);
    wire.width = 29;
    wire.fail_after_page = true;
    assert!(
        run(
            &mut wire,
            QL,
            &Job { copies: 2, ..job },
            None,
            None,
            crate::device::local_day
        )
        .unwrap_err()
        .uncertain
    );
    assert_eq!(
        wire.pages, 1,
        "an error after completion still prevents sending another page"
    );
    assert!(
        crate::device::validate(&Job {
            experimental: false,
            ..job
        })
        .is_err()
    );
    mask.rect(0, 0, 1, 1, true);
    assert!(
        Layout::for_job(&Job {
            print_mode: Default::default(),
            model: QL,
            mask: &mask,
            copies: 1,
            experimental: true,
            density: 1,
            offset: Default::default(),
            media: Media::Gap,
        })
        .is_err()
    );
}

#[test]
fn saved_usb_selections_cannot_cross_simulation_sessions() {
    assert!(check_transport("usb:simulated:QL-800", false).is_err());
    assert!(check_transport("usb:/dev/usb/lp0", true).is_err());
    assert!(check_transport("usb:simulated:QL-800", true).is_ok());
    assert!(check_transport("usb:/dev/usb/lp0", false).is_ok());
}

#[cfg(not(target_os = "linux"))]
#[test]
fn physical_usb_is_unavailable_on_this_platform() {
    assert!(discover().unwrap().is_empty());
    assert!(open("usb:/dev/usb/lp0".into(), true).is_err());
}

#[test]
fn brother_jobs_reject_calibration_that_would_move_frozen_dots() {
    let mut mask = Mask::blank(343, 472);
    mask.rect(40, 50, 1, 1, true);
    let job = Job {
        print_mode: Default::default(),
        model: QL,
        mask: &mask,
        copies: 1,
        density: 1,
        experimental: true,
        media: Media::Continuous,
        offset: crate::profiles::Offset { x: 1, y: 0 },
    };
    assert!(
        crate::device::validate(&job)
            .unwrap_err()
            .contains("offsets to zero")
    );
    assert!(job.image().is_err());
    let mut wire = Simulated::new(QL);
    assert!(
        !run(&mut wire, QL, &job, None, None, crate::device::local_day)
            .unwrap_err()
            .uncertain
    );
    assert_eq!(wire.pages, 0);
}

#[test]
fn numbered_brother_pages_use_each_preflighted_mask() {
    let mut p = crate::Project::demo();
    p.master.retarget(&QL).unwrap();
    p.master.width_mm = 29.;
    p.master.height_mm = 40.;
    p.master.media = Some(Media::Continuous);
    p.master.set_built_in_layout(false).unwrap();
    p.master.dynamic_fields = true;
    p.master.layers = vec![crate::Layer {
        name: "Serial".into(),
        x: 56.,
        y: 50.,
        width: 200.,
        height: 50.,
        rotation: 0.,
        locked: false,
        hidden: false,
        group: None,
        kind: crate::LayerKind::text("{serial}", 24., true, "left"),
    }];
    p.approve(0).unwrap();
    let a = &p.approvals[0];
    let job = Job {
        print_mode: Default::default(),
        model: QL,
        mask: &a.mask,
        copies: 3,
        experimental: true,
        density: 1,
        offset: Default::default(),
        media: a.media(),
    };
    let t = a.numbered.as_ref().unwrap();
    let range = p.next_range(a, 3).unwrap().unwrap();
    let masks = crate::device::numbered_masks(&job, t, range).unwrap();
    let mut wire = Simulated::new(QL);
    run(
        &mut wire,
        QL,
        &job,
        Some(&masks),
        None,
        crate::device::local_day,
    )
    .unwrap();
    assert_eq!(wire.pages, 3);
    let expected: Vec<_> = (0..3)
        .map(|i| {
            let mask = t.mask(range.at(i).unwrap()).unwrap();
            let image = Job { mask: &mask, ..job }.image().unwrap();
            blake3::hash(&image.bits)
        })
        .collect();
    assert_ne!(expected[0], expected[1]);
    assert_ne!(expected[1], expected[2]);
    assert_eq!(wire.page_digests, expected);
}

#[test]
fn numbered_pages_stop_when_the_approved_day_ends() {
    let mut mask = Mask::blank(343, 472);
    mask.dpi = QL.dpi;
    mask.rect(19, 39, 1, 1, true);
    let job = Job {
        print_mode: Default::default(),
        model: QL,
        mask: &mask,
        copies: 2,
        experimental: true,
        density: 1,
        offset: Default::default(),
        media: Media::Continuous,
    };
    let masks = [mask.clone(), mask.clone()];
    let approval_day = chrono::NaiveDate::from_ymd_opt(2026, 6, 30).unwrap();
    let date = crate::numbering::FrozenDate {
        stamp: "2026-06-30T23:59:59+00:00".into(),
        values: Default::default(),
    };
    for valid_pages in [0, 1] {
        let mut wire = Simulated::new(QL);
        let mut checked = 0;
        let failure = run(&mut wire, QL, &job, Some(&masks), Some(&date), || {
            let day = if checked < valid_pages {
                approval_day
            } else {
                approval_day.succ_opt().unwrap()
            };
            checked += 1;
            day
        })
        .unwrap_err();
        assert_eq!(wire.pages, valid_pages);
        assert_eq!(failure.uncertain, valid_pages > 0);
        assert!(failure.detail.contains("Approve today"));
    }
}
