use epub3_kindle::{Compression, ConvertOptions, OutputFormat, file, memory};

use crate::audit_support::epub;
use crate::audit_support::palm::{PalmDb, assert_record_pointer, reconstruct_text};
use crate::audit_support::temp::TempDir;

fn plain() -> ConvertOptions {
    ConvertOptions {
        compression: Compression::None,
        ..ConvertOptions::default()
    }
}

fn dual(input: Vec<u8>, label: &str) -> Vec<u8> {
    let tmp = TempDir::new(label);
    let src = tmp.write("input.epub", &input);
    let dst = tmp.path().join("output.mobi");
    file::convert(
        &src,
        &dst,
        &ConvertOptions {
            compression: Compression::None,
            ..ConvertOptions::default()
        },
    )
    .expect("Dual MOBI conversion");
    std::fs::read(dst).expect("read Dual MOBI")
}

#[test]
fn palmdb_record_table_and_mobi0_are_self_consistent() {
    // REQ: FMT-PDB-001..FMT-PDB-005, FMT-MOBI-001..FMT-MOBI-005, FMT-EXTH-001..FMT-EXTH-003
    let out = memory::convert(
        &epub::minimal_reflowable(),
        &ConvertOptions {
            compression: Compression::None,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let db = PalmDb::parse(&out).expect("PalmDB geometry");
    assert!(db.record_count() > 2);
    let h = db.mobi_header(0).expect("MOBI record 0");
    assert_eq!(h.encoding, 65001, "KF8 text encoding must be UTF-8");
    assert!(h.version >= 8, "AZW3 path must contain a KF8 MOBI header");
    assert!(
        h.record_size == 4096 || h.record_size == 0,
        "PalmDOC text record size must be coherent"
    );
    assert_record_pointer(&db, h.first_resource, "first resource", true)
        .expect("first-resource pointer");
    if let Some(indx) = h.indx_record {
        assert_record_pointer(&db, indx, "INDX", true).unwrap();
    }
}

#[test]
fn palmdoc_none_and_compressed_modes_reconstruct_identical_text() {
    // REQ: FMT-PDOC-001..FMT-PDOC-005
    let input = epub::large_text(180_000);
    let none = memory::convert(
        &input,
        &ConvertOptions {
            compression: Compression::None,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let compressed = memory::convert(
        &input,
        &ConvertOptions {
            compression: Compression::PalmDoc,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let db0 = PalmDb::parse(&none).unwrap();
    let h0 = db0.mobi_header(0).unwrap();
    let db1 = PalmDb::parse(&compressed).unwrap();
    let h1 = db1.mobi_header(0).unwrap();
    assert_eq!(h0.compression, 1);
    assert_eq!(h1.compression, 2);
    let t0 = reconstruct_text(&db0, &h0).unwrap();
    let t1 = reconstruct_text(&db1, &h1).unwrap();
    assert_eq!(
        t0, t1,
        "compression choice must not alter the logical text stream"
    );
    assert!(String::from_utf8_lossy(&t1).contains("AUTH_LARGE_END"));
}

#[test]
fn all_observable_record_pointers_are_bounded_by_actual_palmdb_count() {
    // REQ: FMT-PDB-002, FMT-MOBI-004, FMT-EXTH-002, VAL-005
    let out = memory::convert(
        &epub::large_text(250_000),
        &ConvertOptions {
            compression: Compression::PalmDoc,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let db = PalmDb::parse(&out).unwrap();
    let h = db.mobi_header(0).unwrap();
    assert_record_pointer(&db, h.first_resource, "first resource", true).unwrap();
    if let Some(indx) = h.indx_record {
        assert_record_pointer(&db, indx, "INDX", true).unwrap();
    }
    for exth in [121u32, 201, 202] {
        if let Some(v) = h.exth_u32(exth) {
            if exth == 121 {
                assert_record_pointer(&db, v, "KF8 boundary target", false).unwrap();
            }
            // Cover offsets are relative to first_resource and checked in cover test.
        }
    }
}

#[test]
fn cover_and_thumbnail_metadata_resolve_to_real_image_records() {
    // REQ: AMZ-COVER-001..AMZ-COVER-002, FMT-RES-001, FMT-COVER-001..FMT-COVER-002, SEM-009
    let out = memory::convert(
        &epub::cover_png(),
        &ConvertOptions {
            compression: Compression::None,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let db = PalmDb::parse(&out).unwrap();
    let h = db.mobi_header(0).unwrap();
    let first = h.first_resource as usize;
    assert!(first < db.record_count());
    for (ty, label) in [(201u32, "cover"), (202u32, "thumbnail")] {
        let rel = h
            .exth_u32(ty)
            .unwrap_or_else(|| panic!("missing EXTH {ty} {label}")) as usize;
        let idx = first.checked_add(rel).expect("resource index overflow");
        assert!(
            idx < db.record_count(),
            "{label} resource index outside PalmDB"
        );
        let record = db.record(idx).unwrap();
        assert!(
            record.starts_with(&[0xff, 0xd8, 0xff]),
            "{label} must resolve to Kindle-compatible JPEG bytes"
        );
    }
}

#[test]
fn embedded_font_is_emitted_as_a_font_resource_for_plain_and_idpf_obfuscated_input() {
    // REQ: FONT-001..FONT-006, SEM-010
    for (index, input) in [epub::embedded_font(false), epub::embedded_font(true)]
        .into_iter()
        .enumerate()
    {
        let out = dual(input, &format!("font-{index}"));
        let db = PalmDb::parse(&out).unwrap();
        let mut font_records = 0usize;
        for i in 0..db.record_count() {
            let rec = db.record(i).unwrap();
            if rec.starts_with(b"FONT") {
                font_records += 1;
            }
        }
        assert!(
            font_records >= 1,
            "CSS-referenced embedded font must resolve to an emitted FONT resource"
        );
    }
}

#[test]
fn auxiliary_kf8_records_that_are_emitted_have_in_range_geometry() {
    // REQ: FMT-FDST-001..FMT-FDST-003, FMT-INDX-001..FMT-INDX-003, FMT-AUX-001..FMT-AUX-003
    let out = memory::convert(
        &epub::large_text(300_000),
        &ConvertOptions {
            compression: Compression::PalmDoc,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let db = PalmDb::parse(&out).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..db.record_count() {
        let rec = db.record(i).unwrap();
        for magic in [b"FDST".as_slice(), b"INDX", b"FCIS", b"FLIS", b"DATP"] {
            if rec.starts_with(magic) {
                seen.insert(String::from_utf8_lossy(magic).to_string());
            }
        }
    }
    assert!(
        seen.contains("FDST"),
        "KF8 flow map is required for converter output with multiple flows/resources"
    );
    assert!(
        seen.contains("INDX"),
        "KF8 index records must be present for navigable output"
    );
    assert!(
        seen.contains("FCIS") && seen.contains("FLIS"),
        "control records must be physically present when advertised"
    );
    // DATP exact contents are deliberately not asserted: no authoritative exact-parity contract is available.
}

#[test]
fn kf8_auxiliary_and_index_pointers_resolve_to_expected_record_families() {
    // REQ: FMT-FDST-001, FMT-INDX-001..FMT-INDX-003, FMT-SKEL-001, FMT-FRAG-001, FMT-NCX-001, FMT-GUIDE-001, FMT-AUX-003
    let out = memory::convert(
        &epub::large_text(220_000),
        &ConvertOptions {
            compression: Compression::PalmDoc,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    let db = PalmDb::parse(&out).unwrap();
    let h = db.mobi_header(0).unwrap();
    for (ptr, magic, label) in [
        (h.fdst_record, b"FDST".as_slice(), "FDST"),
        (h.ncx_record, b"INDX".as_slice(), "NCX INDX"),
        (h.fragment_index, b"INDX".as_slice(), "fragment INDX"),
        (h.skeleton_index, b"INDX".as_slice(), "skeleton INDX"),
        (h.guide_index, b"INDX".as_slice(), "guide INDX"),
    ] {
        if let Some(ptr) = ptr {
            assert_record_pointer(&db, ptr, label, false).unwrap();
            assert!(
                db.record(ptr as usize).unwrap().starts_with(magic),
                "{label} pointer does not resolve to expected record signature"
            );
        }
    }
    if let Some(ptr) = h.datp_index {
        assert_record_pointer(&db, ptr, "DATP", false).unwrap();
        assert!(
            db.record(ptr as usize).unwrap().starts_with(b"DATP"),
            "DATP pointer, if present, must resolve to DATP"
        );
    }
}

#[test]
fn writing_mode_and_page_progression_metadata_do_not_contradict_source_semantics() {
    // REQ: FMT-META-525, FMT-META-527
    let vertical = memory::convert(
        &epub::vertical_japanese(),
        &ConvertOptions {
            compression: Compression::None,
            ..ConvertOptions::default()
        },
    )
    .expect("vertical converts");
    let vdb = PalmDb::parse(&vertical).expect("PalmDB");
    let vh = vdb.mobi_header(0).expect("MOBI");
    if let Some(mode) = vh.exth_text(525) {
        assert!(
            mode.contains("vertical"),
            "emitted writing-mode metadata contradicts vertical source: {mode}"
        );
    }

    let rtl = memory::convert(
        &epub::rtl_progression(),
        &ConvertOptions {
            compression: Compression::None,
            ..ConvertOptions::default()
        },
    )
    .expect("rtl progression converts");
    let rdb = PalmDb::parse(&rtl).expect("PalmDB");
    let rh = rdb.mobi_header(0).expect("MOBI");
    if let Some(progression) = rh.exth_text(527) {
        assert_eq!(
            progression, "rtl",
            "emitted page-progression metadata contradicts source"
        );
    }

    let horizontal_rtl_input = epub::horizontal_rtl_direction_pages();
    let horizontal_rtl =
        memory::convert(&horizontal_rtl_input, &plain()).expect("horizontal RTL AZW3 converts");
    let hdb = PalmDb::parse(&horizontal_rtl).expect("horizontal RTL PalmDB");
    let hh = hdb.mobi_header(0).expect("horizontal RTL MOBI header");
    assert_eq!(
        hh.exth_text(525).as_deref(),
        Some("horizontal-rl"),
        "RTL body direction must set KF8 writing direction independently of page progression"
    );
    assert_eq!(hh.exth_text(527).as_deref(), Some("rtl"));

    let dual = memory::convert(
        &horizontal_rtl_input,
        &ConvertOptions {
            format: OutputFormat::Mobi,
            compression: Compression::None,
        },
    )
    .expect("horizontal RTL Dual MOBI converts");
    let dual_db = PalmDb::parse(&dual).expect("horizontal RTL Dual PalmDB");
    let kf7 = dual_db.mobi_header(0).expect("Dual KF7 header");
    let kf8_index = kf7.exth_u32(121).expect("Dual KF8 boundary") as usize;
    let kf8 = dual_db.mobi_header(kf8_index).expect("Dual KF8 header");
    assert_eq!(kf8.exth_text(525).as_deref(), Some("horizontal-rl"));
    assert_eq!(kf8.exth_text(527).as_deref(), Some("rtl"));

    let left_horizontal_rtl_progression =
        memory::convert(&epub::horizontal_ltr_with_rtl_progression(), &plain())
            .expect("left-to-right horizontal EPUB with RTL progression converts");
    let ldb = PalmDb::parse(&left_horizontal_rtl_progression).expect("control PalmDB");
    let lh = ldb.mobi_header(0).expect("control MOBI header");
    assert_eq!(lh.exth_text(525).as_deref(), Some("horizontal-lr"));
    assert_eq!(lh.exth_text(527).as_deref(), Some("rtl"));

    let primary_mode = memory::convert(&epub::horizontal_primary_mode_rl(), &plain())
        .expect("explicit reflowable horizontal-rl mode converts");
    let primary_db = PalmDb::parse(&primary_mode).expect("primary mode PalmDB");
    let primary_header = primary_db.mobi_header(0).expect("primary mode MOBI header");
    assert_eq!(
        primary_header.exth_text(525).as_deref(),
        Some("horizontal-rl")
    );
    assert_eq!(primary_header.exth_text(527).as_deref(), Some("ltr"));

    let primary_tb = memory::convert(&epub::horizontal_primary_mode_tb(), &plain())
        .expect("explicit horizontal-tb primary mode converts");
    let primary_tb_db = PalmDb::parse(&primary_tb).expect("horizontal-tb PalmDB");
    let primary_tb_header = primary_tb_db
        .mobi_header(0)
        .expect("horizontal-tb MOBI header");
    assert_eq!(
        primary_tb_header.exth_text(525).as_deref(),
        Some("horizontal-lr"),
        "CSS horizontal-tb must normalize to the existing Kindle horizontal-lr value"
    );
    assert_eq!(primary_tb_header.exth_text(527).as_deref(), Some("ltr"));

    let css_rtl = memory::convert(&epub::horizontal_css_rtl_direction(), &plain())
        .expect("CSS-directed horizontal RTL EPUB converts");
    let css_rtl_db = PalmDb::parse(&css_rtl).expect("CSS-directed PalmDB");
    let css_rtl_header = css_rtl_db.mobi_header(0).expect("CSS-directed MOBI header");
    assert_eq!(
        css_rtl_header.exth_text(525).as_deref(),
        Some("horizontal-rl")
    );
    assert_eq!(css_rtl_header.exth_text(527).as_deref(), Some("rtl"));

    let scoped_css = memory::convert(
        &epub::horizontal_css_scoped_and_conditional_direction(),
        &plain(),
    )
    .expect("scoped and conditional CSS direction fixture converts");
    let scoped_db = PalmDb::parse(&scoped_css).expect("scoped CSS PalmDB");
    let scoped_header = scoped_db.mobi_header(0).expect("scoped CSS MOBI header");
    assert_eq!(
        scoped_header.exth_text(525).as_deref(),
        Some("horizontal-lr"),
        "body.foo and @media rules without a common root basis must not flip the publication"
    );
    assert_eq!(scoped_header.exth_text(527).as_deref(), Some("rtl"));

    let one_document_css = memory::convert(
        &epub::horizontal_css_direction_only_on_one_document(),
        &plain(),
    )
    .expect("one-document CSS direction fixture converts");
    let one_document_db = PalmDb::parse(&one_document_css).expect("one-document CSS PalmDB");
    let one_document_header = one_document_db
        .mobi_header(0)
        .expect("one-document CSS MOBI header");
    assert_eq!(
        one_document_header.exth_text(525).as_deref(),
        Some("horizontal-lr")
    );
    assert_eq!(one_document_header.exth_text(527).as_deref(), Some("rtl"));

    let print_css = memory::convert(&epub::horizontal_css_print_only_direction(), &plain())
        .expect("print-only CSS direction fixture converts");
    let print_db = PalmDb::parse(&print_css).expect("print-only CSS PalmDB");
    let print_header = print_db.mobi_header(0).expect("print-only CSS MOBI header");
    assert_eq!(
        print_header.exth_text(525).as_deref(),
        Some("horizontal-lr"),
        "print-only CSS must not set the publication-wide screen direction"
    );
    assert_eq!(print_header.exth_text(527).as_deref(), Some("rtl"));

    let mixed_direction = memory::convert(&epub::horizontal_mixed_direction_tie(), &plain())
        .expect("mixed chapter directions convert");
    let mixed_db = PalmDb::parse(&mixed_direction).expect("mixed direction PalmDB");
    let mixed_header = mixed_db
        .mobi_header(0)
        .expect("mixed direction MOBI header");
    assert_eq!(
        mixed_header.exth_text(525).as_deref(),
        Some("horizontal-lr"),
        "a tie between explicit chapter directions must use the LTR default"
    );
    assert_eq!(mixed_header.exth_text(527).as_deref(), Some("rtl"));

    let mixed_majority = memory::convert(&epub::horizontal_mixed_direction_majority(), &plain())
        .expect("mixed chapter direction majority converts");
    let majority_db = PalmDb::parse(&mixed_majority).expect("mixed majority PalmDB");
    let majority_header = majority_db
        .mobi_header(0)
        .expect("mixed majority MOBI header");
    assert_eq!(
        majority_header.exth_text(525).as_deref(),
        Some("horizontal-rl"),
        "a strict RTL majority among explicit chapter directions sets horizontal-rl"
    );
    assert_eq!(majority_header.exth_text(527).as_deref(), Some("rtl"));

    let local_bidi = memory::convert(&epub::horizontal_local_bidi_text(), &plain())
        .expect("local bidi text converts");
    let local_db = PalmDb::parse(&local_bidi).expect("local bidi PalmDB");
    let local_header = local_db.mobi_header(0).expect("local bidi MOBI header");
    assert_eq!(
        local_header.exth_text(525).as_deref(),
        Some("horizontal-lr")
    );
    let local_text_bytes =
        reconstruct_text(&local_db, &local_header).expect("reconstruct local bidi text");
    let local_text = String::from_utf8_lossy(&local_text_bytes);
    assert!(local_text.contains("AUTH_HORIZONTAL_DIRECTION_1"));
    assert!(local_text.contains("مرحبا"));

    let fixed_explicit = memory::convert(&epub::fixed_layout_primary_horizontal_rl(), &plain())
        .expect("fixed-layout explicit horizontal-rl mode converts");
    let fixed_db = PalmDb::parse(&fixed_explicit).expect("fixed-layout PalmDB");
    let fixed_header = fixed_db.mobi_header(0).expect("fixed-layout MOBI header");
    assert_eq!(
        fixed_header.exth_text(525).as_deref(),
        Some("horizontal-rl")
    );
}

#[test]
fn emitted_resc_record_is_structurally_bounded_and_reflects_fixed_layout_source() {
    // REQ: FMT-RESC-001
    let out = memory::convert(
        &epub::fixed_layout(),
        &ConvertOptions {
            compression: Compression::None,
            ..ConvertOptions::default()
        },
    )
    .expect("fixed layout converts");
    let db = PalmDb::parse(&out).expect("PalmDB");
    let mut found = None;
    for i in 0..db.record_count() {
        let record = db.record(i).expect("record");
        if record.starts_with(b"RESC") {
            found = Some(record);
            break;
        }
    }
    let resc = found.expect("fixed-layout output must expose a RESC record when the format requires resource/spine projection");
    assert!(
        resc.len() >= 16,
        "RESC record must contain its framing prefix"
    );
    let printable = String::from_utf8_lossy(resc);
    assert!(
        printable.contains("pre-paginated")
            || printable.contains("orientation")
            || printable.contains("spine"),
        "RESC payload must carry source-derived fixed-layout/resource semantics rather than an unrelated payload"
    );
}
