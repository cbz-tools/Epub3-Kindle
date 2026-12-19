use std::path::Path;

use epub3_kindle::{Compression, ConvertOptions, OutputFormat, WarningCode, file, memory};

use crate::audit_support::epub;
use crate::audit_support::palm::{
    PalmDb, assert_record_pointer, parse_fdst, reconstruct_text, reconstruct_text_raw,
};
use crate::audit_support::semantic::{SourceModel, TargetProjection, decode_embed_number};
use crate::audit_support::temp::TempDir;

#[test]
fn conversion_is_deterministic_for_identical_input_and_options() {
    // REQ: VAL-001, VAL-004
    let input = epub::minimal_reflowable();
    let options = ConvertOptions {
        compression: Compression::PalmDoc,
        ..ConvertOptions::default()
    };
    let a = memory::convert(&input, &options).unwrap();
    let b = memory::convert(&input, &options).unwrap();
    assert_eq!(
        a, b,
        "same input/options must produce structurally comparable deterministic output"
    );
}

#[test]
fn static_form_keeps_distinct_readable_controls_in_both_kf8_outputs() {
    let input = epub::static_form_boundaries();
    for (name, format) in [
        ("AZW3", OutputFormat::Azw3),
        ("Dual MOBI", OutputFormat::Mobi),
    ] {
        let tmp = TempDir::new("static-form-warning");
        let src = tmp.write("input.epub", &input);
        let extension = if format == OutputFormat::Azw3 {
            "azw3"
        } else {
            "mobi"
        };
        let dst = tmp.path().join(format!("output.{extension}"));
        let cli = std::process::Command::new(env!("CARGO_BIN_EXE_epub3-kindle"))
            .arg(&src)
            .arg("-o")
            .arg(&dst)
            .output()
            .expect("run warning-bearing CLI conversion");
        assert_eq!(
            cli.status.code(),
            Some(1),
            "{name}: warning-bearing success exit status"
        );
        assert!(dst.is_file(), "{name}: warning-bearing output exists");
        assert!(
            String::from_utf8_lossy(&cli.stderr).contains("warning[W001]:"),
            "{name}: CLI W001"
        );
        let outcome = memory::convert_with_warnings(
            &input,
            &ConvertOptions {
                format,
                compression: Compression::None,
            },
        )
        .expect("form degradation must produce a warning-bearing output");
        assert!(
            outcome
                .warnings()
                .iter()
                .any(|warning| warning.code == WarningCode::W001),
            "{name}: W001"
        );
        let db = PalmDb::parse(outcome.value()).expect("independent PalmDB parse");
        let kf8_index = if format == OutputFormat::Mobi {
            db.mobi_header(0)
                .unwrap()
                .exth_u32(121)
                .expect("Dual KF8 boundary") as usize
        } else {
            0
        };
        let header = db.mobi_header(kf8_index).expect("KF8 header");
        assert!(header.version >= 8, "{name}: KF8 reading section");
        let raw = String::from_utf8(
            reconstruct_text(&db, &header).expect("independent KF8 text extraction"),
        )
        .unwrap();
        let mut visible = String::new();
        let mut in_tag = false;
        for ch in raw.chars() {
            match ch {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => visible.push(ch),
                _ => {}
            }
        }
        assert!(
            visible.contains("AUDIT_BEFORE AUDIT_FORM_LABEL AUDIT_FORM_BUTTON AUDIT_AFTER"),
            "{name}: distinct controls and surrounding prose: {visible}"
        );
        assert!(
            visible.contains("AUDIT_INLINE_PREAUDIT_INLINE_MIDAUDIT_INLINE_POST"),
            "{name}: unrelated inline text"
        );
        assert!(
            visible.contains("AUDIT_SINGLE_LABEL_END"),
            "{name}: one label's inline descendants"
        );
        assert!(
            visible.contains("AUDIT SPACE EXISTING SPACE AUDIT BUTTON"),
            "{name}: existing whitespace"
        );
        assert!(
            !raw.contains("<form") && !raw.contains("<button") && !raw.contains("<input"),
            "{name}: form remains static"
        );
    }
}

#[test]
fn alternate_xhtml_content_preserves_real_fallback_image_in_both_kf8_outputs() {
    // REQ: UFH-002. Each mechanism has its own synthetic EPUB and independent
    // PalmDB/KF8 image-record assertion, separate from OPF fallback tests.
    for kind in ["picture", "srcset", "object"] {
        let input = epub::alternate_xhtml_image(kind);
        for (format_name, format) in [
            ("AZW3", OutputFormat::Azw3),
            ("Dual MOBI", OutputFormat::Mobi),
        ] {
            let tmp = TempDir::new("alternate-xhtml-warning");
            let src = tmp.write("input.epub", &input);
            let extension = if format == OutputFormat::Azw3 {
                "azw3"
            } else {
                "mobi"
            };
            let dst = tmp.path().join(format!("output.{extension}"));
            let cli = std::process::Command::new(env!("CARGO_BIN_EXE_epub3-kindle"))
                .arg(&src)
                .arg("-o")
                .arg(&dst)
                .output()
                .expect("run alternate-content CLI conversion");
            assert_eq!(
                cli.status.code(),
                Some(1),
                "{kind}/{format_name}: warning-bearing success"
            );
            assert!(dst.is_file(), "{kind}/{format_name}: output exists");
            assert!(
                String::from_utf8_lossy(&cli.stderr).contains("warning[W002]:"),
                "{kind}/{format_name}: CLI W002"
            );

            let outcome = memory::convert_with_warnings(
                &input,
                &ConvertOptions {
                    format,
                    compression: Compression::None,
                },
            )
            .expect("alternate content must convert");
            assert!(
                outcome
                    .warnings()
                    .iter()
                    .any(|warning| warning.code == WarningCode::W002),
                "{kind}/{format_name}: API W002"
            );
            let db = PalmDb::parse(outcome.value()).expect("independent PalmDB parse");
            let kf8_index = if format == OutputFormat::Mobi {
                db.mobi_header(0)
                    .unwrap()
                    .exth_u32(121)
                    .expect("Dual KF8 boundary") as usize
            } else {
                0
            };
            let target = TargetProjection::parse_at(outcome.value(), kf8_index)
                .expect("independent KF8 projection");
            assert!(
                target.header.version >= 8,
                "{kind}/{format_name}: KF8 section"
            );
            let raw = &target.rawml;
            let before = format!("AUDIT_BEFORE_{kind}");
            let after = format!("AUDIT_AFTER_{kind}");
            assert!(
                raw.find(&before).unwrap() < raw.find("AUDIT_FALLBACK_IMAGE").unwrap(),
                "{kind}/{format_name}: before/image order"
            );
            assert!(
                raw.find("AUDIT_FALLBACK_IMAGE").unwrap() < raw.find(&after).unwrap(),
                "{kind}/{format_name}: image/after order"
            );
            if kind == "object" {
                assert!(
                    raw.contains("AUDIT_OBJECT_TEXT"),
                    "{format_name}: object fallback text"
                );
            }
            assert!(
                !raw.contains("<picture")
                    && !raw.contains("<source")
                    && !raw.contains("<object")
                    && !raw.contains("srcset="),
                "{kind}/{format_name}: unsupported mechanism removed"
            );
            let image_tag = raw
                .split("<img")
                .nth(1)
                .expect("fallback img retained")
                .split('>')
                .next()
                .unwrap();
            let embed = image_tag
                .split("kindle:embed:")
                .nth(1)
                .expect("fallback img has Kindle reference");
            let number = decode_embed_number(embed.split(['?', '"', '\'']).next().unwrap())
                .expect("decode independent base32 embed number");
            let record = target
                .embedded_bytes(number)
                .expect("image reference resolves to actual record");
            let pixel = image::load_from_memory(record)
                .expect("referenced image record decodes")
                .to_rgb8();
            assert_eq!(
                pixel.get_pixel(0, 0).0,
                [230, 20, 40],
                "{kind}/{format_name}: referenced record must be fallback image, not candidate"
            );
        }
    }
}

fn assert_fixed_page_flow(
    source: &SourceModel,
    target: &TargetProjection<'_>,
    section_index: usize,
    fdst_ranges: &[(u32, u32)],
    raw: &[u8],
) {
    let source_page = &source.sections[section_index];
    let target_page = &target.sections[section_index];
    assert!(
        source_page.fixed && target_page.fixed,
        "page {section_index} is fixed"
    );
    assert_eq!(
        target_page.visible_text, source_page.visible_text,
        "page {section_index} reading text and order"
    );
    assert_eq!(
        target_page.images.len(),
        1,
        "page {section_index} image count"
    );
    let flow = target_page.images[0]
        .strip_prefix("kindle:flow:")
        .expect("fixed page references a presentation flow");
    let flow_number = flow
        .split('?')
        .next()
        .unwrap()
        .parse::<usize>()
        .expect("decimal page-flow number");
    let (start, end) = fdst_ranges[flow_number];
    let svg = std::str::from_utf8(&raw[start as usize..end as usize]).expect("UTF-8 page SVG");
    let viewport = source_page
        .viewport
        .as_deref()
        .expect("source page viewport");
    let section_raw = target
        .rawml
        .split("<html")
        .nth(section_index + 1)
        .expect("target page section")
        .split("</html>")
        .next()
        .unwrap();
    assert!(
        section_raw.contains(&format!("content=\"{viewport}\"")),
        "page {section_index} retains its source viewport: {section_raw}"
    );
    assert!(
        svg.contains("width=\"100%\" height=\"100%\""),
        "page {section_index} image fills its declared viewport"
    );
    let embed = svg
        .split("kindle:embed:")
        .nth(1)
        .expect("page SVG references an image record");
    let embed_number = decode_embed_number(embed.split(['?', '"', '\'']).next().unwrap())
        .expect("decode page image reference");
    let record = target
        .embedded_bytes(embed_number)
        .expect("page image record exists");
    let source_href = &source_page.images[0].0;
    let expected = &source
        .resources
        .get(source_href)
        .expect("source page image resource")
        .1;
    let actual_pixel = image::load_from_memory(record)
        .expect("target page image decodes")
        .to_rgba8();
    let expected_pixel = image::load_from_memory(expected)
        .expect("source page image decodes")
        .to_rgba8();
    assert_eq!(
        actual_pixel.dimensions(),
        expected_pixel.dimensions(),
        "page {section_index} image dimensions"
    );
    assert_eq!(
        actual_pixel.get_pixel(0, 0),
        expected_pixel.get_pixel(0, 0),
        "page {section_index} image must resolve to its own source image"
    );
}

#[test]
fn distinct_fixed_pages_preserve_source_flows_in_azw3_and_dual_kf8() {
    // REQ: LAYOUT-005, SEM-011. The two fixed source pages contain different
    // images so a count-only check cannot pass if both link to one record.
    let input = epub::fixed_layout_distinct_pages();
    let source = SourceModel::parse(&input).expect("independent fixed source model");
    assert_eq!(source.sections.len(), 2);
    assert_eq!(
        source
            .sections
            .iter()
            .map(|s| s.images[0].0.as_str())
            .collect::<Vec<_>>(),
        ["EPUB/images/page.png", "EPUB/images/page2.png"]
    );
    for (name, format) in [
        ("AZW3", OutputFormat::Azw3),
        ("Dual MOBI", OutputFormat::Mobi),
    ] {
        let output = memory::convert(
            &input,
            &ConvertOptions {
                format,
                compression: Compression::None,
            },
        )
        .expect("fixed layout converts");
        let db = PalmDb::parse(&output).expect("independent PalmDB");
        let kf8_index = if format == OutputFormat::Mobi {
            db.mobi_header(0)
                .unwrap()
                .exth_u32(121)
                .expect("Dual KF8 boundary") as usize
        } else {
            0
        };
        let target =
            TargetProjection::parse_at(&output, kf8_index).expect("independent KF8 projection");
        assert!(target.header.version >= 8, "{name}: KF8 section");
        assert_eq!(
            target.sections.len(),
            source.sections.len(),
            "{name}: spine page count"
        );
        assert_eq!(
            target.exth_text(122).as_deref(),
            Some("true"),
            "{name}: fixed signal"
        );
        let resc = target.resc_metadata().expect("independent RESC metadata");
        for (key, expected) in [
            ("rendition:orientation", source.orientation.as_deref()),
            ("rendition:spread", source.spread.as_deref()),
            ("rendition:viewport", source.viewport.as_deref()),
        ] {
            assert_eq!(
                resc.get(key).map(String::as_str),
                expected,
                "{name}: RESC {key}"
            );
        }
        let spine = target
            .resc_spine_properties()
            .expect("independent RESC spine");
        assert_eq!(spine.len(), 2, "{name}: RESC page count");
        for (index, ((_, properties, linear), page)) in
            spine.iter().zip(&source.sections).enumerate()
        {
            assert_eq!(
                properties, &page.source_properties,
                "{name}: page {index} spread side"
            );
            assert!(*linear, "{name}: page {index} remains linear");
        }
        let fdst_index = target
            .header
            .global_record_index(
                target.header.fdst_record.expect("KF8 FDST"),
                if kf8_index == 0 {
                    "global"
                } else {
                    "section-relative"
                },
            )
            .unwrap();
        let fdst = parse_fdst(target.db.record(fdst_index).unwrap()).expect("independent FDST");
        let raw = reconstruct_text_raw(&target.db, &target.header)
            .expect("independent KF8 text and flows");
        let svg_flows = fdst
            .ranges
            .iter()
            .filter(|(start, end)| {
                std::str::from_utf8(&raw[*start as usize..*end as usize])
                    .is_ok_and(|flow| flow.contains("<svg"))
            })
            .count();
        assert_eq!(svg_flows, 2, "{name}: exactly two fixed page SVG flows");
        let first = target.rawml.find(&source.sections[0].visible_text).unwrap();
        let second = target.rawml.find(&source.sections[1].visible_text).unwrap();
        assert!(first < second, "{name}: source spine order");
        for index in 0..2 {
            assert_fixed_page_flow(&source, &target, index, &fdst.ranges, &raw);
        }
        assert_ne!(
            target.sections[0].images[0], target.sections[1].images[0],
            "{name}: pages must use distinct flows"
        );
    }
}

#[test]
fn mixed_reflow_and_fixed_page_remain_distinct_in_azw3_and_dual_kf8() {
    // REQ: LAYOUT-008, SEM-012. This is separate from the two-page fixed
    // fixture: a reflow section must not acquire a fixed page presentation.
    let input = epub::mixed_layout();
    let source = SourceModel::parse(&input).expect("independent mixed source model");
    assert_eq!(
        source
            .sections
            .iter()
            .map(|section| section.fixed)
            .collect::<Vec<_>>(),
        [false, true]
    );
    for (name, format) in [
        ("AZW3", OutputFormat::Azw3),
        ("Dual MOBI", OutputFormat::Mobi),
    ] {
        let output = memory::convert(
            &input,
            &ConvertOptions {
                format,
                compression: Compression::None,
            },
        )
        .expect("mixed layout converts");
        let db = PalmDb::parse(&output).expect("independent PalmDB");
        let kf8_index = if format == OutputFormat::Mobi {
            db.mobi_header(0)
                .unwrap()
                .exth_u32(121)
                .expect("Dual KF8 boundary") as usize
        } else {
            0
        };
        let target =
            TargetProjection::parse_at(&output, kf8_index).expect("independent KF8 projection");
        assert_eq!(target.sections.len(), 2, "{name}: mixed spine order");
        assert_eq!(
            target
                .sections
                .iter()
                .map(|section| section.fixed)
                .collect::<Vec<_>>(),
            [false, true],
            "{name}: separate layout classification"
        );
        assert_eq!(
            target.sections[0].visible_text, source.sections[0].visible_text,
            "{name}: reflow text"
        );
        assert!(
            target.sections[0].images.is_empty(),
            "{name}: reflow section has no page flow"
        );
        let spine = target
            .resc_spine_properties()
            .expect("independent mixed RESC spine");
        assert_eq!(spine.len(), 2, "{name}: mixed RESC section count");
        for (index, ((_, properties, _), section)) in spine.iter().zip(&source.sections).enumerate()
        {
            assert_eq!(
                properties, &section.source_properties,
                "{name}: source layout override {index}"
            );
        }
        let fdst_index = target
            .header
            .global_record_index(
                target.header.fdst_record.expect("KF8 FDST"),
                if kf8_index == 0 {
                    "global"
                } else {
                    "section-relative"
                },
            )
            .unwrap();
        let fdst =
            parse_fdst(target.db.record(fdst_index).unwrap()).expect("independent mixed FDST");
        let raw = reconstruct_text_raw(&target.db, &target.header)
            .expect("independent mixed KF8 text and flows");
        let svg_flows = fdst
            .ranges
            .iter()
            .filter(|(start, end)| {
                std::str::from_utf8(&raw[*start as usize..*end as usize])
                    .is_ok_and(|flow| flow.contains("<svg"))
            })
            .count();
        assert_eq!(svg_flows, 1, "{name}: only fixed section has page SVG flow");
        assert_fixed_page_flow(&source, &target, 1, &fdst.ranges, &raw);
    }
}

#[test]
fn file_api_accepts_only_epub_input_and_declared_azw3_or_mobi_outputs() {
    // REQ: API-001..API-004
    let tmp = TempDir::new("extensions");
    let src = tmp.write("input.epub", &epub::minimal_reflowable());
    let bad_input = tmp.write("input.bin", &epub::minimal_reflowable());
    let options = ConvertOptions {
        compression: Compression::PalmDoc,
        ..ConvertOptions::default()
    };
    let input_error = file::convert(&bad_input, tmp.path().join("bad-input.azw3"), &options)
        .expect_err("non-EPUB input extension must be rejected before conversion");
    assert!(
        input_error.to_string().contains("unsupported input"),
        "input extension failure must be classified as unsupported input: {input_error}"
    );
    let azw3_options = ConvertOptions {
        format: OutputFormat::Mobi,
        ..options
    };
    let mobi_options = ConvertOptions {
        format: OutputFormat::Azw3,
        ..options
    };
    assert!(file::convert(&src, tmp.path().join("book.AZW3"), &azw3_options).is_ok());
    assert!(file::convert(&src, tmp.path().join("book.MoBi"), &mobi_options).is_ok());
    for bad in ["book.bin", "book.azw", "book.txt", "book"] {
        assert!(
            file::convert(&src, tmp.path().join(bad), &options).is_err(),
            "unsupported output extension {bad} must be explicit error"
        );
    }
}

#[test]
fn failed_conversion_does_not_destroy_an_existing_destination() {
    // REQ: API-005
    let tmp = TempDir::new("atomic");
    let src = tmp.write("broken.epub", &epub::broken_spine());
    let dst = tmp.write("book.azw3", b"KEEP_EXISTING_OUTPUT");
    let options = ConvertOptions {
        compression: Compression::PalmDoc,
        ..ConvertOptions::default()
    };
    assert!(file::convert(&src, &dst, &options).is_err());
    assert_eq!(
        std::fs::read(&dst).unwrap(),
        b"KEEP_EXISTING_OUTPUT",
        "failure must not truncate/replace a previously valid destination"
    );
}

#[test]
fn amazon_individual_html_size_boundary_warns_and_converts_at_and_above_limit() {
    // REQ: AMZ-QA-001, SEC-005
    let (below, at) = epub::html_size_boundary(29_999_999, 30_000_000);
    assert!(
        memory::convert(&below, &ConvertOptions::default()).is_ok(),
        "an individual XHTML document below Amazon's decimal 30 MB limit must convert"
    );
    let at_outcome = memory::convert_with_warnings(&at, &ConvertOptions::default())
        .expect("an individual XHTML document at the guidance limit must convert");
    assert!(
        !at_outcome.value().is_empty()
            && at_outcome
                .warnings()
                .iter()
                .any(|warning| warning.code == WarningCode::W006),
        "the exact-boundary output must exist with one publishing warning"
    );
    let (_, above) = epub::html_size_boundary(30_000_000, 30_000_001);
    let above_outcome = memory::convert_with_warnings(&above, &ConvertOptions::default())
        .expect("an individual XHTML document above the guidance limit must convert");
    assert!(!above_outcome.value().is_empty());
    assert!(
        above_outcome
            .warnings()
            .iter()
            .any(|warning| warning.code == WarningCode::W006)
    );
}

#[test]
fn amazon_html_document_count_boundary_warns_and_converts_at_and_above_limit() {
    // REQ: AMZ-QA-002, SEC-006
    let accepted = epub::html_file_count(299);
    assert!(
        memory::convert(&accepted, &ConvertOptions::default()).is_ok(),
        "299 HTML/XHTML content documents must be accepted"
    );
    let accepted_with_resources = epub::html_file_count_with_non_html_resources(299, 64);
    assert!(
        memory::convert(&accepted_with_resources, &ConvertOptions::default()).is_ok(),
        "non-HTML ZIP resources must not count toward Amazon's HTML document limit"
    );
    for count in [300, 538] {
        let outcome = memory::convert_with_warnings(
            &epub::html_file_count(count),
            &ConvertOptions::default(),
        )
        .unwrap_or_else(|error| panic!("{count} HTML/XHTML documents must convert: {error}"));
        assert!(!outcome.value().is_empty());
        assert!(
            outcome
                .warnings()
                .iter()
                .any(|warning| warning.code == WarningCode::W006)
        );
    }
}

#[test]
fn audit_sources_do_not_import_private_production_parsers_or_serializer_helpers() {
    // REQ: VAL-002, VAL-005
    let sources = [
        include_str!("../audit_support/palm.rs"),
        include_str!("../audit_support/epub.rs"),
        include_str!("epub_input.rs"),
        include_str!("format.rs"),
        include_str!("semantics.rs"),
        include_str!("batch2.rs"),
        include_str!("../audit_support/semantic.rs"),
        include_str!("dual.rs"),
        include_str!("validation.rs"),
    ];
    let forbidden = [
        "::".to_owned() + "kf8::",
        "::".to_owned() + "mobi::",
        "::".to_owned() + "container::",
        "::".to_owned() + "epub::",
        "::".to_owned() + "kindle::",
        "include!(\"../../src/".to_owned(),
        "include_str!(\"../../src/".to_owned(),
    ];
    for source in sources {
        for needle in &forbidden {
            assert!(
                !source.contains(needle.as_str()),
                "authority-first audit imports/reuses private production implementation: {needle}"
            );
        }
    }
}

#[test]
fn public_cli_exposes_one_canonical_mobi_path_without_characterization_switches() {
    // REQ: DUAL-009, API-006
    let exe = env!("CARGO_BIN_EXE_epub3-kindle");
    let output = std::process::Command::new(exe)
        .arg("--help")
        .output()
        .expect("run CLI --help");
    assert!(output.status.success(), "CLI --help must succeed");
    let help = String::from_utf8_lossy(&output.stdout);
    let removed_variant_switch = ["mobi", "variant"].join("-");
    assert!(
        !help.contains(&removed_variant_switch),
        "characterization-only MOBI variant switch must not be public"
    );
}

fn assert_dual_mobi(path: &Path) {
    let bytes = std::fs::read(path).expect("read Dual MOBI output");
    let db = PalmDb::parse(&bytes).expect("parse Dual MOBI output");
    let kf7 = db.mobi_header(0).expect("Dual MOBI KF7 header");
    assert!(kf7.version < 8, "MOBI output must begin with a KF7 section");
    let kf8_index = kf7
        .exth_u32(121)
        .expect("Dual MOBI must identify the KF8 section") as usize;
    assert_record_pointer(&db, kf8_index as u32, "EXTH 121 KF8 boundary", false).unwrap();
    assert!(
        kf8_index > 0,
        "Dual MOBI KF8 section must follow KF7 records"
    );
    assert_eq!(
        db.record(kf8_index - 1).unwrap(),
        b"BOUNDARY",
        "Dual MOBI must place BOUNDARY immediately before KF8 Record 0"
    );
    assert!(
        db.mobi_header(kf8_index).unwrap().version >= 8,
        "Dual MOBI boundary must point to a KF8 section"
    );
}

fn assert_kf8_only(path: &Path) {
    let bytes = std::fs::read(path).expect("read KF8-only output");
    let db = PalmDb::parse(&bytes).expect("parse KF8-only output");
    let header = db.mobi_header(0).expect("KF8-only MOBI header");
    assert!(header.version >= 8, "AZW3 output must begin with KF8");
    assert!(
        header.exth_u32(121).is_none(),
        "KF8-only output must not expose a Dual MOBI KF8 boundary"
    );
}

#[test]
fn public_cli_defaults_to_dual_mobi_and_preserves_explicit_outputs_and_options() {
    let exe = Path::new(env!("CARGO_BIN_EXE_epub3-kindle"));
    let tmp = TempDir::new("cli-contract");
    let input_dir = tmp.path().join("input");
    let output_dir = tmp.path().join("outputs");
    std::fs::create_dir_all(&input_dir).unwrap();
    std::fs::create_dir_all(&output_dir).unwrap();
    let input = tmp.write("input/input.epub", &epub::minimal_reflowable());

    let default = std::process::Command::new(exe)
        .arg(&input)
        .output()
        .expect("run CLI with default output");
    assert!(
        default.status.success(),
        "default CLI conversion must succeed: {}",
        String::from_utf8_lossy(&default.stderr)
    );
    let default_mobi = input.with_extension("mobi");
    assert!(
        default_mobi.is_file(),
        "default output must replace .epub with .mobi: {}",
        default_mobi.display()
    );
    assert_dual_mobi(&default_mobi);

    let explicit_mobi = output_dir.join("explicit.mobi");
    let explicit = std::process::Command::new(exe)
        .arg("-o")
        .arg(&explicit_mobi)
        .arg(&input)
        .output()
        .expect("run CLI with explicit MOBI output");
    assert!(
        explicit.status.success(),
        "explicit MOBI conversion must succeed: {}",
        String::from_utf8_lossy(&explicit.stderr)
    );
    assert!(
        explicit_mobi.is_file(),
        "explicit full MOBI path must be honored"
    );
    assert_dual_mobi(&explicit_mobi);

    let explicit_azw3 = output_dir.join("explicit.azw3");
    let azw3 = std::process::Command::new(exe)
        .arg(&input)
        .arg("-o")
        .arg(&explicit_azw3)
        .output()
        .expect("run CLI with explicit AZW3 output");
    assert!(
        azw3.status.success(),
        "explicit AZW3 conversion must succeed: {}",
        String::from_utf8_lossy(&azw3.stderr)
    );
    assert!(
        explicit_azw3.is_file(),
        "explicit full AZW3 path must be honored"
    );
    assert_kf8_only(&explicit_azw3);

    let options_output = output_dir.join("options.azw3");
    let options = std::process::Command::new(exe)
        .args(["-c0", "-verbose", "-dont_append_source", "-donotaddsource"])
        .arg("-o")
        .arg(&options_output)
        .arg(&input)
        .output()
        .expect("run CLI with preserved KindleGen-compatible options");
    assert!(
        options.status.success(),
        "preserved CLI options must succeed: {}",
        String::from_utf8_lossy(&options.stderr)
    );
    assert!(
        options_output.is_file(),
        "option conversion must write output"
    );
    let output_path = options_output.to_string_lossy();
    assert!(
        String::from_utf8_lossy(&options.stderr).contains(&*output_path),
        "-verbose must report the full output path"
    );
    assert_kf8_only(&options_output);

    let c1_output = output_dir.join("c1.mobi");
    let c1 = std::process::Command::new(exe)
        .args(["-c1", "-o"])
        .arg(&c1_output)
        .arg(&input)
        .output()
        .expect("run CLI with -c1");
    assert!(c1.status.success(), "-c1 must remain accepted");
    assert_dual_mobi(&c1_output);

    let c2 = std::process::Command::new(exe)
        .arg("-c2")
        .arg(&input)
        .output()
        .expect("run CLI with unsupported -c2");
    assert_eq!(
        c2.status.code(),
        Some(2),
        "-c2 must remain an explicit error"
    );
    assert!(
        String::from_utf8_lossy(&c2.stderr).contains("HUFF-CDIC compression is not supported"),
        "-c2 error must explain the unsupported compression"
    );

    let combined = std::process::Command::new(exe)
        .args(["-c0", "-c1"])
        .arg(&input)
        .output()
        .expect("run CLI with conflicting compression options");
    assert_eq!(
        combined.status.code(),
        Some(2),
        "-c0 and -c1 must remain mutually exclusive"
    );
}

#[test]
fn public_cli_preserves_help_and_version_aliases() {
    let exe = Path::new(env!("CARGO_BIN_EXE_epub3-kindle"));
    for flag in ["-h", "--help"] {
        let output = std::process::Command::new(exe)
            .arg(flag)
            .output()
            .expect("run CLI help alias");
        assert!(output.status.success(), "{flag} must succeed");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("Usage: epub3-kindle"),
            "{flag} must print usage"
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("input.epub -> input.mobi"),
            "{flag} must document the default .mobi output"
        );
    }
    for flag in ["-V", "--version"] {
        let output = std::process::Command::new(exe)
            .arg(flag)
            .output()
            .expect("run CLI version alias");
        assert!(output.status.success(), "{flag} must succeed");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            env!("CARGO_PKG_VERSION"),
            "{flag} must print the package version"
        );
    }
}

#[test]
fn public_cli_distinguishes_clean_warning_and_failure_exit_statuses() {
    let exe = Path::new(env!("CARGO_BIN_EXE_epub3-kindle"));
    let tmp = TempDir::new("cli-warning-status");

    let clean_input = tmp.write("clean.epub", &epub::minimal_reflowable());
    let clean_output = tmp.path().join("clean.azw3");
    let clean = std::process::Command::new(exe)
        .arg(&clean_input)
        .arg("-o")
        .arg(&clean_output)
        .output()
        .expect("run clean CLI conversion");
    assert_eq!(clean.status.code(), Some(0));
    assert!(clean_output.is_file(), "clean conversion must write output");
    assert!(!String::from_utf8_lossy(&clean.stderr).contains("warning["));

    let warning_input = tmp.write("warning.epub", &epub::scripting());
    let warning_output = tmp.path().join("warning.azw3");
    let warning = std::process::Command::new(exe)
        .arg(&warning_input)
        .arg("-o")
        .arg(&warning_output)
        .output()
        .expect("run warning CLI conversion");
    assert_eq!(warning.status.code(), Some(1));
    assert!(
        warning_output.is_file(),
        "warning-success conversion must write output"
    );
    assert!(String::from_utf8_lossy(&warning.stderr).contains("warning[W001]:"));

    let failure_input = tmp.write("failure.epub", &epub::malformed_xhtml());
    let failure_output = tmp.path().join("failure.azw3");
    let failure = std::process::Command::new(exe)
        .arg(&failure_input)
        .arg("-o")
        .arg(&failure_output)
        .output()
        .expect("run failing CLI conversion");
    assert_eq!(failure.status.code(), Some(2));
    assert!(
        !failure_output.exists(),
        "failed conversion must not leave an output artifact"
    );
    assert!(String::from_utf8_lossy(&failure.stderr).contains("error:"));
}
