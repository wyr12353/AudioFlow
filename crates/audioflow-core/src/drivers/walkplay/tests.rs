    use super::*;

    #[test]
    fn flat_pk_biquad_is_unity() {
        let b = compute_walkplay_biquad(1000.0, 0.0, 0.75, FilterType::PK);
        let b0 = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let b1 = i32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        let neg_a1 = i32::from_le_bytes([b[12], b[13], b[14], b[15]]);
        assert_eq!(b0, 1_073_741_824);
        assert_eq!(b1, -neg_a1);
    }

    #[test]
    fn peq_packet_roundtrip_matches_tp35_probe() {
        let mut rx = [0u8; 64];
        rx[28] = 0xE8;
        rx[29] = 0x03;
        rx[30] = 0xC0;
        rx[31] = 0x00;
        rx[32] = 0x00;
        rx[33] = 0x00;
        rx[34] = 0x02;
        let parsed = parse_peq_band_packet_for_scheme(5, &rx, 1000.0, None);
        assert!(parsed.enabled);
        assert_eq!(parsed.freq, 1000.0);
        assert!((parsed.q - 0.75).abs() < 0.01);
        assert!((parsed.gain - 0.0).abs() < 0.01);
        assert_eq!(parsed.filter_type, FilterType::PK);

        let pkt = build_peq_write_packet_for_scheme(&parsed, 1, None);
        assert_eq!(pkt.len(), 37);
        assert_eq!(&pkt[27..34], &[0xE8, 0x03, 0xC0, 0x00, 0x00, 0x00, 0x02]);
    }

    #[test]
    fn scheme11_write_applies_frequency_and_peak_q_compensation() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 12_000.0,
            gain: 6.0,
            q: 2.0,
        };
        let pkt = build_peq_write_packet_for_scheme(&band, 101, Some(11));
        let wire_freq = u16::from_le_bytes([pkt[27], pkt[28]]);
        let wire_q = u16::from_le_bytes([pkt[29], pkt[30]]) as f64 / 256.0;
        let freq_send = 12_000.0 / SCHEME11_FREQ_FACTOR;
        let ratio = (std::f64::consts::PI * (freq_send / SCHEME11_Q_DESIGN_FS)).cos();
        let expected_q = 2.0 / ratio;

        assert_eq!(wire_freq, 12_276);
        assert!((wire_q - expected_q).abs() < 0.02);
        assert!(wire_q > 2.5);
        assert_eq!(
            &pkt[7..27],
            &compute_walkplay_biquad(freq_send, 6.0, expected_q, FilterType::PK)
        );
    }

    #[test]
    fn tanchjim_q_limit_is_applied_before_scheme11_compensation() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 12_000.0,
            gain: 6.0,
            q: 8.0,
        };
        let pkt = build_peq_write_packet_for_scheme_with_q_limit(
            &band,
            101,
            Some(11),
            TANCHJIM_TTGK_Q_MAX,
        );
        let wire_q = u16::from_le_bytes([pkt[29], pkt[30]]) as f64 / 256.0;
        let freq_send = 12_000.0 / SCHEME11_FREQ_FACTOR;
        let expected_q = 5.0 / scheme11_q_ratio(freq_send, FilterType::PK);

        assert!((wire_q - expected_q).abs() < 0.02);
        assert!(wire_q > 6.5);
    }

    #[test]
    fn tanchjim_q_limit_also_applies_to_non_compensated_schemes() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1_000.0,
            gain: 0.0,
            q: 8.0,
        };
        let pkt =
            build_peq_write_packet_for_scheme_with_q_limit(&band, 1, Some(16), TANCHJIM_TTGK_Q_MAX);
        assert_eq!(u16::from_le_bytes([pkt[29], pkt[30]]), 1_280);
    }

    #[test]
    fn scheme11_lowpass_compensates_frequency_but_not_q() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::LP,
            freq: 8_000.0,
            gain: 0.0,
            q: 2.0,
        };
        let pkt = build_peq_write_packet_for_scheme(&band, 101, Some(11));
        assert_eq!(u16::from_le_bytes([pkt[27], pkt[28]]), 8_184);
        assert_eq!(u16::from_le_bytes([pkt[29], pkt[30]]), 512);
    }

    #[test]
    fn scheme11_read_undoes_compensation_for_roundtrip() {
        let original = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 12_000.0,
            gain: 6.0,
            q: 2.0,
        };
        let pkt = build_peq_write_packet_for_scheme(&original, 101, Some(11));
        let mut rx = [0u8; 64];
        rx[0] = REPORT_ID;
        rx[1..1 + pkt.len()].copy_from_slice(&pkt);

        let raw = parse_peq_band_packet_for_scheme(0, &rx, 1_000.0, None);
        assert_eq!(raw.freq, 12_276.0);
        assert!((raw.q - 2.83).abs() < 0.02);

        let corrected = parse_peq_band_packet_for_scheme(0, &rx, 1_000.0, Some(11));
        assert!((corrected.freq - 12_000.0).abs() < 0.5);
        assert!((corrected.q - 2.0).abs() < 0.03);
        assert_eq!(corrected.gain, 6.0);
    }

    #[test]
    fn scheme11_probe_exposes_ls_lp_hp_without_high_shelf() {
        let driver = WalkPlayDriver::new();
        let hid = HidDeviceInfo {
            path: "hid://scheme11_tp13".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x3302,
            pid: 0x13D4,
            version: 0,
            manufacturer: Some("WalkPlay".into()),
            product: Some("EPZ TP13".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let caps = driver.probe(&hid).expect("Scheme 11 probe");
        assert_eq!(caps.peq_bands, 8);
        assert_eq!(
            caps.filter_types,
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        assert_eq!(driver.meta_for(&hid.path).scheme, Some(11));
        assert_eq!(caps.peq_q_max, Some(10.0));
        assert!(caps.has_dac_filter);
        assert!(caps.has_dac_work_mode);
        assert!(caps.has_dac_balance);
        assert!(caps.has_mic_gain);
        assert!(caps.has_led_switch);
        assert_eq!(caps.extra_controls.len(), 2);
    }

    #[test]
    fn tanchjim_ttgk_probe_exposes_official_q_limit() {
        let driver = WalkPlayDriver::new();
        let hid = HidDeviceInfo {
            path: "hid://tanchjim_ola_ii".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x3302,
            pid: 0xC20C,
            version: 0,
            manufacturer: Some("TANCHJIM".into()),
            product: Some("TANCHJIM-OLA II DSP".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let caps = driver.probe(&hid).expect("Tanchjim Scheme 11 probe");

        assert_eq!(driver.meta_for(&hid.path).scheme, Some(11));
        assert_eq!(caps.peq_q_max, Some(5.0));
        assert!(driver.is_tanchjim_ttgk(&hid.path));
    }

    #[test]
    fn tanchjim_space_pro_is_peak_only_but_space_pro_at_keeps_full_types() {
        let make_hid = |path: &str, pid: u16, product: &str| HidDeviceInfo {
            path: path.into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x3302,
            pid,
            version: 0,
            manufacturer: Some("TANCHJIM".into()),
            product: Some(product.into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let driver = WalkPlayDriver::new();
        let pro = make_hid(
            "hid://tanchjim_space_pro",
            TANCHJIM_SPACE_PRO_PID,
            "TANCHJIM-SPACE PRO",
        );
        let pro_at = make_hid(
            "hid://tanchjim_space_pro_at",
            0x4307,
            "TANCHJIM-SPACE PRO AT",
        );
        let stargate = make_hid("hid://tanchjim_stargate_ii", 0x43D4, "TANCHJIM-STARGATE II");

        let pro_caps = driver.probe(&pro).expect("SPACE PRO capabilities");
        let pro_at_caps = driver.probe(&pro_at).expect("SPACE PRO AT capabilities");
        let stargate_caps = driver.probe(&stargate).expect("STARGATE II capabilities");

        assert_eq!(pro_caps.filter_types, vec![FilterType::PK]);
        assert!(driver.meta_for(&pro.path).is_space_pro);
        assert!(!driver.meta_for(&pro_at.path).is_space_pro);
        assert_eq!(
            pro_at_caps.filter_types,
            vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ]
        );
        assert!(pro_at_caps.filter_types.contains(&FilterType::LSQ));
        assert_eq!(
            constrain_model_filter_type(true, Some(16), true, FilterType::LSQ),
            FilterType::PK
        );
        assert_eq!(
            constrain_model_filter_type(false, Some(16), false, FilterType::LSQ),
            FilterType::LSQ
        );
        assert!(pro_at_caps.has_dac_filter);
        assert!(pro_at_caps.has_dac_work_mode);
        assert!(pro_at_caps.has_dac_balance);
        assert!(pro_at_caps.has_dre_switch);
        assert!(!pro_at_caps.has_mic_gain);
        assert!(!pro_at_caps.has_led_switch);
        assert_eq!(pro_at_caps.extra_controls.len(), 2);
        assert_eq!(pro_at_caps.extra_controls[0].key, "hw_volume");
        assert_eq!(pro_at_caps.extra_controls[1].key, "ttgk_adc_gain");

        assert!(stargate_caps.has_global_gain);
        assert!(!stargate_caps.has_dac_filter);
        assert!(!stargate_caps.has_dac_work_mode);
        assert!(!stargate_caps.has_dac_balance);
        assert!(!stargate_caps.has_dre_switch);
        assert!(!stargate_caps.has_mic_gain);
        assert!(!stargate_caps.has_led_switch);
        assert_eq!(stargate_caps.extra_controls.len(), 1);
        assert_eq!(stargate_caps.extra_controls[0].key, "ttgk_adc_gain");
    }

    #[test]
    fn mic_gain_encoding_edges() {
        assert_eq!(encode_mic_gain(0.0), (0x00, 0x00));
        assert_eq!(encode_mic_gain(15.0), (0xFF, 0x7F));
        assert_eq!(encode_mic_gain(-15.0), (0x01, 0x80));
        let (lo, hi) = encode_mic_gain(-6.0);
        let mut rx = [0u8; 64];
        rx[3] = 0x02;
        rx[4] = lo;
        rx[5] = hi;
        assert!((decode_mic_gain(&rx) + 6.0).abs() <= 0.5);
    }

    #[test]
    fn tanchjim_ttgk_adc_gain_uses_signed_single_byte() {
        assert_eq!(build_ttgk_adc_gain_payload(-15), [1, 2, 2, 0, 0xF1]);
        assert_eq!(build_ttgk_adc_gain_payload(15), [1, 2, 2, 0, 0x0F]);
        assert_eq!(build_ttgk_adc_gain_payload(99), [1, 2, 2, 0, 0x0F]);

        let mut rx = [0u8; 64];
        rx[5] = 0xF1;
        assert_eq!(decode_ttgk_adc_gain(&rx), -15);
        rx[5] = 10;
        assert_eq!(decode_ttgk_adc_gain(&rx), 10);
        rx[5] = 0x7F;
        assert_eq!(decode_ttgk_adc_gain(&rx), 15);
    }

    #[test]
    fn balance_packet_symmetry() {
        let (l1, l2) = build_balance_packets(-10);
        assert_eq!(l1[3], 0x01);
        assert_eq!(l1[5], 10);
        assert_eq!(l2[5], 0);
        let (r1, r2) = build_balance_packets(12);
        assert_eq!(r1[5], 0);
        assert_eq!(r2[3], 0x00);
        assert_eq!(r2[5], 12);
        let (c1, c2) = build_balance_packets(0);
        assert_eq!((c1[3], c1[4], c1[5]), (0x01, 0x00, 0));
        assert_eq!((c2[3], c2[4], c2[5]), (0x00, 0x00, 0));
    }

    #[test]
    fn walkplay_scheme_classification() {
        assert_eq!(
            classify_scheme(0x3302, 0x43E6, Some("TP35 Pro")),
            (Some(16), 10, true)
        );
        assert_eq!(
            classify_scheme(0x3302, 0x44D1, Some("Octave")),
            (Some(18), 10, true)
        );
        assert_eq!(
            classify_scheme(0x3302, 0x4353, Some("TRUTHEAR KEYX")),
            (Some(15), 8, false)
        );
        assert_eq!(classify_scheme(0x3302, 0x2010, None), (Some(17), 5, false));
        // iBasso Family A (DC04 Ultra / Macchiato) must get 10-band IBASSO_SCHEME, not Scheme 20 or 8-band fallback
        assert_eq!(
            classify_scheme(0x0661, 0x0883, Some("DC04 Ultra")),
            (Some(IBASSO_SCHEME), 10, false)
        );
        assert_eq!(
            classify_scheme(0x0661, 0x0881, Some("Macchiato")),
            (Some(IBASSO_SCHEME), 10, false)
        );
    }

    #[test]
    fn ibasso_plaintext_peq_and_preamp_roundtrip() {
        let band = PeqBand {
            index: 3,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 105.0,
            gain: -4.5,
            q: 0.71,
        };
        let payload = build_ibasso_peq_write_packet(&band, 7, -6.0);
        assert_eq!(payload.len(), 35);
        assert_eq!(&payload[0..5], &[WRITE, CMD_PEQ_VALUES, 31, 7, 3]);
        assert_eq!(payload[33], 1); // LSQ
        assert_eq!(payload[34] as i8, -6); // totalGain unscaled i8

        let mut rx = [0u8; 64];
        rx[0] = REPORT_ID;
        rx[1..36].copy_from_slice(&payload);
        let parsed = parse_ibasso_band_packet(3, &rx, 1000.0);
        assert!(parsed.enabled);
        assert_eq!(parsed.filter_type, FilterType::LSQ);
        assert_eq!(parsed.freq, 105.0);
        assert!((parsed.gain + 4.5).abs() < 0.02);
        assert!((parsed.q - 0.71).abs() < 0.02);
        assert_eq!(rx[35] as i8, -6);
    }

    #[test]
    fn bypass_peq_bands_emits_unity_pk_without_silence() {
        assert!(bypass_peq_bands(&[]).is_empty());
        let src = vec![
            PeqBand {
                index: 0,
                enabled: true,
                filter_type: FilterType::LSQ,
                freq: 80.0,
                gain: 3.5,
                q: 0.71,
            },
            PeqBand {
                index: 1,
                enabled: false,
                filter_type: FilterType::HSQ,
                freq: 3200.0,
                gain: -2.25,
                q: 2.4,
            },
        ];
        let bypassed = bypass_peq_bands(&src);
        assert_eq!(bypassed.len(), 2);
        for (a, b) in src.iter().zip(bypassed.iter()) {
            assert!(b.enabled);
            assert_eq!(b.index, a.index);
            assert_eq!(b.filter_type, FilterType::PK);
            assert_eq!(b.freq, a.freq);
            assert_eq!(b.gain, 0.0);
            assert_eq!(b.q, a.q);

            // Verify generated wire frame carries unity Q30 b0 (not all-zero silence) + PK(2)
            let pkt = build_peq_write_packet_for_scheme(b, 1, None);
            let b0 = i32::from_le_bytes([pkt[7], pkt[8], pkt[9], pkt[10]]);
            assert_eq!(b0, 1_073_741_824);
            assert_eq!(pkt[33], 2); // FilterType::PK
        }
    }

    #[test]
    fn space_toggle_without_cached_curve_errors_and_other_walkplay_frames_unchanged() {
        let driver = WalkPlayDriver::new();
        let space_hid = HidDeviceInfo {
            path: r"\\?\hid#vid_3302&pid_4367#space_pro_at".to_string(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x3302,
            pid: 0x4367,
            version: 0,
            manufacturer: Some("TANCHJIM".to_string()),
            product: Some("TANCHJIM-SPACE PRO AT".to_string()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 0x01,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        assert!(driver.probe(&space_hid).is_some());
        assert!(driver.is_space(&space_hid.path));
        let space_caps = driver.probe(&space_hid).expect("SPACE probe");
        let space_volume = space_caps
            .extra_controls
            .iter()
            .find(|control| control.key == "hw_volume")
            .expect("SPACE volume control");
        assert!(matches!(
            space_volume.kind,
            crate::model::ExtraControlKind::Slider {
                min: 0,
                max: 100,
                ..
            }
        ));
        assert_eq!(device_volume_command(true), 0x85);
        assert_eq!(device_volume_max(true), 100);
        assert_eq!(device_volume_command(false), CMD_DEVICE_VOLUME);
        assert_eq!(device_volume_max(false), 60);

        // No curve cached yet -> must return explicit error without touching HID
        let err = driver
            .set_peq_enabled(&space_hid.path, 1, false)
            .expect_err("SPACE toggle before any curve must error");
        assert!(err.contains("TANCHJIM"));
        let reset_err = driver
            .restore_factory_settings(&space_hid.path)
            .expect_err("Factory reset must remain gated to TP35 Pro");
        assert!(reset_err.contains("TP35 Pro"));

        // Non-SPACE WalkPlay device must NOT be marked as space
        let tp35_hid = HidDeviceInfo {
            path: r"\\?\hid#vid_3302&pid_43e6#tp35".to_string(),
            pid: 0x43E6,
            product: Some("TP35 Pro".to_string()),
            ..space_hid.clone()
        };
        let tp35_caps = driver.probe(&tp35_hid).expect("TP35 Pro capabilities");
        assert!(driver.is_tp35_pro(&tp35_hid.path));
        assert!(!driver.is_space(&tp35_hid.path));
        assert!(!driver.is_tanchjim_ttgk(&tp35_hid.path));
        assert_eq!(
            tp35_caps.filter_types,
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        assert!(tp35_caps.extra_controls.iter().any(|control| {
            control.key == "restore_factory"
                && matches!(control.kind, crate::model::ExtraControlKind::Action)
        }));

        // Pin non-SPACE WalkPlay set_peq_enabled bytes verbatim
        assert_eq!(
            build_set_peq_enabled_payload(0, true),
            [0x01, 0x01, 0x01, 0x01, 0x00]
        );
        assert_eq!(
            build_set_peq_enabled_payload(3, true),
            [0x01, 0x01, 0x01, 0x03, 0x00]
        );
        assert_eq!(
            build_set_peq_enabled_payload(1, false),
            [0x01, 0x01, 0x00, 0x00, 0x00]
        );

        // Pin commit_peq_flash bytes: Tanchjim TTGK sends CMD_SAVE_REG, DSP M sends DSP_M_CMD_SAVE_REG
        assert_eq!(
            build_commit_peq_flash_payload(false, true, false, true),
            &[0x01, 0x01, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_commit_peq_flash_payload(false, true, false, false),
            &[0x01, 0x01, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_commit_peq_flash_payload(false, true, true, true),
            &[0x01, 0x0A, 0x04, 0x00, 0x00, 0xFF, 0xFF]
        );
        // Non-SPACE WalkPlay & iBasso unchanged
        assert_eq!(
            build_commit_peq_flash_payload(false, false, false, true),
            &[0x01, 0x01, 0x01, 0x00]
        );
        assert_eq!(
            build_commit_peq_flash_payload(false, false, false, false),
            &[0x01, 0x01, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_commit_peq_flash_payload(true, false, false, true),
            &[0x01, 0x01, 0x04, 0x00, 0x00, 0x02]
        );
        let reset_commands: Vec<u8> = WALKPLAY_CB_FACTORY_RESET_PAYLOADS
            .iter()
            .map(|payload| payload[1])
            .collect();
        assert_eq!(
            reset_commands,
            vec![
                CMD_ERASE_FLASH,
                CMD_RESTORE_FACTORY,
                CMD_TEMP_WRITE,
                CMD_FLASH_EQ,
                CMD_MIC_GAIN
            ]
        );
    }

    #[test]
    fn tanchjim_ttgk_lineup_classification_and_dre_reverse_logic() {
        // SPACE PRO AT (0x4307) & SPACE II (0x4381) -> Scheme 16 (10B, high/low gain, DRE)
        assert_eq!(classify_scheme(0x3302, 0x4307, None), (Some(16), 10, true));
        assert_eq!(
            classify_scheme(0x3302, 0x4381, Some("TANCHJIM-SPACE II")),
            (Some(16), 10, true)
        );
        // STARGATE II (0x43D4 / 0xF3D4) -> Scheme 15 (8B)
        assert_eq!(classify_scheme(0x3302, 0x43D4, None), (Some(15), 8, false));
        assert_eq!(classify_scheme(0x3302, 0xF3D4, None), (Some(15), 8, false));
        // Wired TTGK DSP lineup -> Scheme 11 (8B)
        for pid in [0x129D, 0xC20C, 0xC222, 0xC226, 0xC22A, 0xC235, 0xC23C] {
            assert_eq!(classify_scheme(0x3302, pid, None), (Some(11), 8, false));
        }
        // Space2Command DRE reverse logic: 0x00 = ON, 0x01 = OFF
        assert_eq!(encode_dre_enabled(true), 0x00);
        assert_eq!(encode_dre_enabled(false), 0x01);
        assert!(decode_dre_enabled(0x00));
        assert!(!decode_dre_enabled(0x01));
    }

    #[test]
    fn walkplay_scheme_filter_types_match_pinned_constraints() {
        for scheme in [10, 20, 21] {
            assert_eq!(
                filter_types_for_scheme(Some(scheme), false),
                vec![FilterType::PK]
            );
        }
        assert_eq!(
            filter_types_for_scheme(Some(11), false),
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        for scheme in [13, 15, 16, 17, 18, 19] {
            assert_eq!(
                filter_types_for_scheme(Some(scheme), false),
                vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ]
            );
            assert_eq!(
                constrain_model_filter_type(false, Some(scheme), false, FilterType::LP),
                FilterType::PK
            );
            assert_eq!(
                constrain_model_filter_type(false, Some(scheme), false, FilterType::HSQ),
                FilterType::HSQ
            );
        }
        assert_eq!(
            constrain_model_filter_type(false, Some(11), false, FilterType::HSQ),
            FilterType::PK
        );
        assert_eq!(
            constrain_model_filter_type(false, Some(11), false, FilterType::LP),
            FilterType::LP
        );
        assert_eq!(
            filter_types_for_scheme(None, false),
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        assert_eq!(
            filter_types_for_scheme(Some(16), true),
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        assert_eq!(
            constrain_model_filter_type(false, Some(16), true, FilterType::LP),
            FilterType::LP
        );
        assert_eq!(
            constrain_model_filter_type(false, Some(16), true, FilterType::HP),
            FilterType::HP
        );
    }

    #[test]
    fn space_dac_work_mode_matches_official_space2command_and_walkplay_unchanged() {
        // Official Space2Command: 00 = Class AB, 01 = Class H
        assert_eq!(encode_dac_work_mode(DacWorkMode::ClassAB, true), 0);
        assert_eq!(encode_dac_work_mode(DacWorkMode::ClassH, true), 1);
        assert_eq!(decode_dac_work_mode(0, true), DacWorkMode::ClassAB);
        assert_eq!(decode_dac_work_mode(1, true), DacWorkMode::ClassH);

        // Generic WalkPlay / EPZ TP35 Pro: 00 = Class H, 01 = Class AB
        assert_eq!(encode_dac_work_mode(DacWorkMode::ClassH, false), 0);
        assert_eq!(encode_dac_work_mode(DacWorkMode::ClassAB, false), 1);
        assert_eq!(decode_dac_work_mode(0, false), DacWorkMode::ClassH);
        assert_eq!(decode_dac_work_mode(1, false), DacWorkMode::ClassAB);
    }

    #[test]
    fn space_readback_preserves_muted_curve_and_detects_external_changes() {
        let user_bands = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 100.0,
            gain: 4.0,
            q: 0.71,
        }];
        let flat_bands = bypass_peq_bands(&user_bands);

        // Muted in AudioFlow + device reads back flat -> stays OFF and keeps cached curve in UI
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            true,
            Some((-4.0, user_bands.clone())),
            false,
            0.0,
            flat_bands.clone(),
        );
        assert!(!r.peq_enabled);
        assert_eq!(r.global_gain_db, -4.0);
        assert_eq!(r.bands[0].gain, 4.0);
        assert!(r.still_muted);
        assert!(r.new_cache.is_none());

        // External Tanchjim APP applied a non-flat curve -> auto-unmutes and refreshes cache
        let ext_bands = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 2500.0,
            gain: -3.0,
            q: 1.5,
        }];
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            true,
            Some((-4.0, user_bands.clone())),
            false,
            -2.0,
            ext_bands.clone(),
        );
        assert!(r.peq_enabled);
        assert_eq!(r.global_gain_db, -2.0);
        assert_eq!(r.bands[0].gain, -3.0);
        assert!(!r.still_muted);
        assert!(r.new_cache.is_some());

        // Freshly connected flat SPACE (official app has EQ OFF) -> syncs as OFF & caches flat
        // bands so toggling ON works immediately
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            false,
            None,
            false,
            0.0,
            flat_bands.clone(),
        );
        assert!(!r.peq_enabled);
        assert!(r.still_muted);
        assert!(r.new_cache.is_some());

        // User explicitly toggled ON while still flat -> stays ON across refresh
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            false,
            Some((0.0, flat_bands.clone())),
            false,
            0.0,
            flat_bands.clone(),
        );
        assert!(r.peq_enabled);
        assert!(!r.still_muted);

        // External official app turned EQ OFF (wrote flat) while AudioFlow had a non-flat curve ON -> syncs as OFF
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            false,
            Some((-4.0, user_bands.clone())),
            false,
            0.0,
            flat_bands.clone(),
        );
        assert!(!r.peq_enabled);
        assert!(r.still_muted);

        // Generic WalkPlay (e.g. EPZ TP35 Pro): muted in AudioFlow + restarted with hardware flat
        // (even if hw_slot_enabled reads true) -> stays OFF and restores stashed user curve in UI!
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((-4.0, user_bands.clone())),
            true,
            0.0,
            flat_bands.clone(),
        );
        assert!(!w.peq_enabled);
        assert!(w.still_muted);
        assert_eq!(w.global_gain_db, -4.0);
        assert_eq!(w.bands[0].gain, 4.0);

        // External WalkPlay app applied a new non-flat curve -> auto-unmutes and loads external curve
        let ext_wp = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 3000.0,
            gain: -2.5,
            q: 1.4,
        }];
        let w2 = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((-4.0, user_bands)),
            true,
            -1.0,
            ext_wp,
        );
        assert!(w2.peq_enabled);
        assert!(!w2.still_muted);
        assert_eq!(w2.global_gain_db, -1.0);
        assert_eq!(w2.bands[0].gain, -2.5);
    }

    #[test]
    fn ibasso_family_a_hw_register_sections_match_js() {
        assert_eq!(build_ibasso_a_read(89, 0x20), [0x80, 63, 8, 89, 32]);
        assert_eq!(
            build_ibasso_a_sec20(2, 8, 1),
            [0x01, 63, 8, 17, 32, 2, 8, 1]
        );
        assert_eq!(
            build_ibasso_a_sec30(1, 3, 2),
            [0x01, 63, 8, 25, 48, 1, 3, 2]
        );
        assert_eq!(
            build_ibasso_a_sec50(1, 1, 0, 2, 5),
            [0x01, 63, 8, 33, 80, 1, 1, 0, 2, 5]
        );
        assert_eq!(encode_ibasso_a_balance(-3), 0);
        assert_eq!(encode_ibasso_a_balance(0), 3);
        assert_eq!(encode_ibasso_a_balance(3), 6);
        assert_eq!(decode_ibasso_a_balance(0), -3);
        assert_eq!(decode_ibasso_a_balance(3), 0);
        assert_eq!(decode_ibasso_a_balance(6), 3);
        assert_eq!(
            decode_ibasso_a_amp_mode(encode_ibasso_a_amp_mode(DacWorkMode::ClassAB)),
            DacWorkMode::ClassAB
        );
        assert_eq!(
            decode_ibasso_a_amp_mode(encode_ibasso_a_amp_mode(DacWorkMode::ClassH)),
            DacWorkMode::ClassH
        );

        let drv = WalkPlayDriver::new();
        let dc04u = HidDeviceInfo {
            path: "hid://ibasso_dc04u".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x0661,
            pid: 0x0883,
            version: 0,
            manufacturer: Some("iBasso".into()),
            product: Some("DC04 Ultra".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let caps = drv.probe(&dc04u).unwrap();
        assert_eq!(caps.peq_bands, 10);
        assert!(caps.has_peq_toggle);
        assert!(caps.has_gain_mode && caps.has_medium_gain);
        assert!(caps.has_dac_filter && caps.has_dac_work_mode);
        assert!(caps.has_dac_balance && caps.balance_max == Some(3));
        assert!(caps.has_dre_switch);
    }

    #[test]
    fn ibasso_d18_protocol_packets_and_caps_match_apk() {
        // Verified against iBassoUAC_2.3.3.apk D18DeviceController & D18Fragment
        assert_eq!(build_ibasso_d18_sec20(3, 8), [0x01, 63, 8, 17, 32, 3, 8, 0]);
        assert_eq!(
            build_ibasso_d18_sec30(encode_ibasso_d18_balance(-4), 1, 2),
            [0x01, 63, 8, 25, 48, 0, 6, 1, 2]
        );
        assert_eq!(
            build_ibasso_d18_sec50(1, 0, 1, 2),
            [0x01, 63, 8, 33, 80, 1, 0, 1, 2]
        );
        assert_eq!(encode_ibasso_d18_balance(-10), 0);
        assert_eq!(encode_ibasso_d18_balance(0), 10);
        assert_eq!(encode_ibasso_d18_balance(10), 20);
        assert_eq!(decode_ibasso_d18_balance(0), -10);
        assert_eq!(decode_ibasso_d18_balance(10), 0);
        assert_eq!(decode_ibasso_d18_balance(20), 10);

        let drv = WalkPlayDriver::new();
        for (pid, prod) in [
            (0x0885u16, "D18"),
            (0x0886u16, "D18 7.1"),
            (0x0899u16, "D18 HiFi"),
        ] {
            let d18 = HidDeviceInfo {
                path: format!("hid://ibasso_d18_{pid:04x}"),
                transport: crate::drivers::TransportKind::Hid,
                vid: 0x0661,
                pid,
                version: 0,
                manufacturer: Some("iBasso".into()),
                product: Some(prod.into()),
                serial: None,
                container_id: None,
                bt_service_uuid: None,
                usage_page: 0xFF00,
                usage: 1,
                input_report_len: 64,
                output_report_len: 64,
                feature_report_len: 0,
                input_report_ids: vec![REPORT_ID],
                output_report_ids: vec![REPORT_ID],
            };
            let caps = drv.probe(&d18).expect("D18 should match");
            assert_eq!(caps.peq_bands, 10);
            assert!(caps.has_peq_toggle);
            assert!(caps.has_gain_mode && caps.has_medium_gain);
            assert!(caps.has_dac_filter && !caps.has_dac_work_mode);
            assert!(caps.has_dac_balance && caps.balance_max == Some(10));
            assert!(!caps.has_dre_switch);
            assert!(caps.extra_controls.iter().any(|c| c.key == "ibasso_dac_gain"));
            assert!(!caps.extra_controls.iter().any(|c| c.key == "ibasso_spdif"));
        }
    }

    #[test]
    fn malformed_and_extreme_packets_decode_safely_without_panics_or_nan() {
        for fill in [0x00u8, 0xFFu8, 0x7Fu8, 0x80u8] {
            let rx = [fill; 64];
            let b = parse_peq_band_packet_for_scheme(0, &rx, 1000.0, None);
            assert!(b.freq.is_finite() && (20.0..=20_000.0).contains(&b.freq));
            assert!(b.gain.is_finite() && (-12.0..=12.0).contains(&b.gain));
            assert!(b.q.is_finite() && (0.1..=16.0).contains(&b.q));

            let ib = parse_ibasso_band_packet(1, &rx, 500.0);
            assert!(ib.freq.is_finite() && (20.0..=20_000.0).contains(&ib.freq));
            assert!(ib.gain.is_finite() && (-12.0..=12.0).contains(&ib.gain));
            assert!(ib.q.is_finite() && (0.1..=16.0).contains(&ib.q));

            assert!(decode_global_gain(&rx).is_finite());
            assert!(decode_mic_gain(&rx).is_finite());
        }
    }

    fn flat_hw_bands() -> Vec<PeqBand> {
        let all_disabled: Vec<PeqBand> = (0..10)
            .map(|i| default_peq_band(i, DEFAULT_BAND_FREQS[i as usize]))
            .collect();
        bypass_peq_bands(&all_disabled)
    }

    #[test]
    fn flat_curves_drop_stale_cached_preamp() {
        let all_disabled: Vec<PeqBand> = (0..10)
            .map(|i| default_peq_band(i, DEFAULT_BAND_FREQS[i as usize]))
            .collect();
        assert_eq!(sanitize_cached_preamp(-12.0, &all_disabled), 0.0);
        assert_eq!(sanitize_cached_preamp(-12.0, &[]), 0.0);

        // Hardware-style flat passthrough bands (enabled 0 dB PK) also carry no cut.
        let flat_pk = bypass_peq_bands(&all_disabled);
        assert_eq!(sanitize_cached_preamp(-12.0, &flat_pk), 0.0);

        // A real boost/cut keeps its cached preamp.
        let mut boosted = flat_pk.clone();
        boosted[2].gain = 3.5;
        assert_eq!(sanitize_cached_preamp(-4.0, &boosted), -4.0);

        // Zero-gain shelves are flat; a shaped shelf is not.
        let mut shelf = flat_pk.clone();
        shelf[0].filter_type = FilterType::LSQ;
        shelf[0].gain = 0.0;
        assert_eq!(sanitize_cached_preamp(-2.0, &shelf), 0.0);
        shelf[0].gain = -2.0;
        assert_eq!(sanitize_cached_preamp(-2.0, &shelf), -2.0);

        // Low/high-pass filters shape the response even without a gain value.
        let mut lowpass = flat_pk;
        lowpass[9].filter_type = FilterType::LP;
        lowpass[9].gain = 0.0;
        assert_eq!(sanitize_cached_preamp(-3.0, &lowpass), -3.0);
    }

    #[test]
    fn legacy_stash_is_migrated_once_and_manual_flat_preamp_survives() {
        let flat_hw = flat_hw_bands();
        let legacy = serde_json::json!({
            "3302:43e6:serial": {
                "muted": true,
                "globalGainDb": -12.0,
                "bands": flat_hw,
            }
        })
        .to_string();
        let (mut map, needs_save) = parse_and_migrate_stash(&legacy).expect("valid legacy stash");
        assert!(needs_save, "legacy stash must be rewritten");
        assert_eq!(map["3302:43e6:serial"].global_gain_db, 0.0);

        // Current-format data is left alone, so a deliberate manual preamp on a
        // flat curve survives reloads.
        map.insert(
            "manual".to_string(),
            EqBypassStashEntry {
                muted: false,
                global_gain_db: -6.0,
                bands: flat_hw,
            },
        );
        let saved = serialize_stash_json(&map).unwrap();
        let (reloaded, needs_save) = parse_and_migrate_stash(&saved).expect("valid current stash");
        assert!(!needs_save);
        assert_eq!(reloaded["3302:43e6:serial"].global_gain_db, 0.0);
        assert_eq!(reloaded["manual"].global_gain_db, -6.0);

        assert!(parse_and_migrate_stash("{broken").is_none());
        assert!(parse_and_migrate_stash(r#"{"version":2,"entries":[]}"#).is_none());
    }

    #[test]
    fn reconcile_clears_stale_preamp_for_flat_stashed_curve() {
        let flat_hw = flat_hw_bands();

        // Hardware still holds the stale -12 dB preamp while the migrated stash
        // says 0 dB: readback reports 0 dB and does not re-pollute the cache.
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            false,
            Some((0.0, flat_hw.clone())),
            true,
            -12.0,
            flat_hw.clone(),
        );
        assert!(w.peq_enabled);
        assert_eq!(w.global_gain_db, 0.0);
        assert_eq!(w.new_cache.as_ref().map(|(g, _)| *g), Some(0.0));

        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((0.0, flat_hw.clone())),
            true,
            -12.0,
            flat_hw.clone(),
        );
        assert!(!w.peq_enabled);
        assert_eq!(w.global_gain_db, 0.0);
        assert!(w.still_muted);

        let s = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            true,
            Some((0.0, flat_hw.clone())),
            false,
            -12.0,
            flat_hw.clone(),
        );
        assert!(!s.peq_enabled);
        assert_eq!(s.global_gain_db, 0.0);
        assert!(s.still_muted);

        // Without any trusted cache entry, flat bands with a non-zero hardware
        // preamp fall back to 0 dB instead of resurrecting the stale cut.
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            false,
            None,
            true,
            -12.0,
            flat_hw,
        );
        assert_eq!(w.global_gain_db, 0.0);
    }

    #[test]
    fn manual_preamp_on_flat_curve_is_preserved_by_readback() {
        let flat_hw = flat_hw_bands();

        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            false,
            Some((-6.0, flat_hw.clone())),
            true,
            -6.0,
            flat_hw.clone(),
        );
        assert!(w.peq_enabled);
        assert!(!w.still_muted);
        assert_eq!(w.global_gain_db, -6.0);
        assert_eq!(w.new_cache.as_ref().map(|(g, _)| *g), Some(-6.0));

        // PEQ OFF with a manual preamp on a flat curve stays OFF.
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((-6.0, flat_hw.clone())),
            false,
            0.0,
            flat_hw.clone(),
        );
        assert!(!w.peq_enabled);
        assert!(w.still_muted);
        assert_eq!(w.global_gain_db, -6.0);

        let s = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            false,
            Some((-6.0, flat_hw.clone())),
            false,
            -6.0,
            flat_hw.clone(),
        );
        assert!(s.peq_enabled);
        assert!(!s.still_muted);
        assert_eq!(s.global_gain_db, -6.0);

        // A shaped curve keeps the hardware preamp as-is.
        let mut boosted = flat_hw.clone();
        boosted[2].gain = 3.5;
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            false,
            Some((-4.0, boosted.clone())),
            true,
            -4.0,
            boosted.clone(),
        );
        assert!(w.peq_enabled);
        assert_eq!(w.global_gain_db, -4.0);

        // A muted shaped curve is restored into the editor without mutating hardware.
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((-4.0, boosted.clone())),
            false,
            0.0,
            flat_hw.clone(),
        );
        assert!(!w.peq_enabled);
        assert_eq!(w.global_gain_db, -4.0);
    }
