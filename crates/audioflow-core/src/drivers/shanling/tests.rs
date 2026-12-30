    use super::*;

    fn encode_cbor_uint(out: &mut Vec<u8>, major: u8, n: u64) {
        let m = major << 5;
        if n < 24 {
            out.push(m | (n as u8));
        } else if n <= u8::MAX as u64 {
            out.push(m | 24);
            out.push(n as u8);
        } else if n <= u16::MAX as u64 {
            out.push(m | 25);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            out.push(m | 26);
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
    }

    fn encode_cbor_int(out: &mut Vec<u8>, n: i64) {
        if n >= 0 {
            encode_cbor_uint(out, 0, n as u64);
        } else {
            encode_cbor_uint(out, 1, (-1 - n) as u64);
        }
    }

    fn encode_cbor_str(out: &mut Vec<u8>, s: &str) {
        encode_cbor_uint(out, 3, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
    }

    #[test]
    fn crc16_x25_and_legacy_match_spec() {
        // Standard RFC / CRC catalogue check value for CRC-16/X-25
        assert_eq!(crc16_x25(b"123456789"), 0x906E);
        // Legacy uses init 0x205F without bit-reversal or final XOR
        let leg = crc16_legacy(b"123456789");
        assert_ne!(leg, 0x906E);
        assert_eq!(crc16_legacy(&[]), 0x205F);
    }

    #[test]
    fn out_frames_chunk_at_43_bytes_and_set_crc_variants() {
        // GET_GRAPH: single chunk, seq forced to 0, legacy CRC covering buf[0..crc_pos)
        let get_frames = build_out_frames("GET_GRAPH GRP=all META=1 EDGE=1", MSG_TYPE_GET_GRAPH, 42);
        assert_eq!(get_frames.len(), 1);
        let f = &get_frames[0];
        assert_eq!(&f[0..6], &[0x01, 0x55, 0xAA, 0x01, 18, 1]);
        assert_eq!(u16::from_le_bytes([f[6], f[7]]), 0); // type 18 forces seq = 0
        let expected_len = "GET_GRAPH GRP=all META=1 EDGE=1\n".len();
        assert_eq!(i32::from_le_bytes([f[8], f[9], f[10], f[11]]) as usize, expected_len);
        assert_eq!(u16::from_le_bytes([f[16], f[17]]) as usize, expected_len);
        let crc_pos = HEADER_LEN + expected_len;
        let expected_crc = crc16_legacy(&f[..crc_pos]);
        assert_eq!(u16::from_le_bytes([f[crc_pos], f[crc_pos + 1]]), expected_crc);

        // SET_NODE > 43 bytes: must split into 2 chunks with X.25 CRC covering buf[1..crc_pos)
        let long_cmd = "SET_NODE ID=uac_peq I=12 T=0 G=-35 F=12500 Q=1000";
        assert!(long_cmd.len() + 1 > MAX_CHUNK_LEN);
        let set_frames = build_out_frames(long_cmd, MSG_TYPE_SET_NODE, 7);
        assert_eq!(set_frames.len(), 2);
        assert_eq!(set_frames[0][5], 0); // isLast = 0
        assert_eq!(set_frames[1][5], 1); // isLast = 1
        assert_eq!(u16::from_le_bytes([set_frames[0][6], set_frames[0][7]]), 7);
        assert_eq!(u16::from_le_bytes([set_frames[0][16], set_frames[0][17]]) as usize, 43);
        let c0 = crc16_x25(&set_frames[0][1..HEADER_LEN + 43]);
        assert_eq!(u16::from_le_bytes([set_frames[0][62], set_frames[0][63]]), c0);
        let rem = (long_cmd.len() + 1) - 43;
        assert_eq!(i32::from_le_bytes([set_frames[1][12], set_frames[1][13], set_frames[1][14], set_frames[1][15]]) as usize, 43);
        assert_eq!(u16::from_le_bytes([set_frames[1][16], set_frames[1][17]]) as usize, rem);
    }

    #[test]
    fn in_assembler_reassembles_multichunk_and_resets_sessions() {
        let mut asm = ShanlingAssembler::new();
        // Noise / wrong direction packet ignored
        assert!(asm.feed_packet(&[0x01, 0x55, 0xAA, 0x01, 0x91, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0xAA]).is_none());

        let mut p1 = [0u8; FRAME_SIZE];
        p1[1] = 0x55;
        p1[2] = 0xAA;
        p1[3] = DIR_IN;
        p1[4] = SUBTYPE_GRAPH_SNAPSHOT;
        p1[5] = 0;
        p1[8..12].copy_from_slice(&6i32.to_le_bytes());
        p1[12..16].copy_from_slice(&0i32.to_le_bytes());
        p1[16..18].copy_from_slice(&3u16.to_le_bytes());
        p1[19..22].copy_from_slice(b"abc");
        assert!(asm.feed_packet(&p1).is_none());

        let mut p2 = [0u8; FRAME_SIZE];
        p2[1] = 0x55;
        p2[2] = 0xAA;
        p2[3] = DIR_IN;
        p2[4] = SUBTYPE_GRAPH_SNAPSHOT;
        p2[5] = 1;
        p2[8..12].copy_from_slice(&6i32.to_le_bytes());
        p2[12..16].copy_from_slice(&3i32.to_le_bytes());
        p2[16..18].copy_from_slice(&3u16.to_le_bytes());
        p2[19..22].copy_from_slice(b"def");
        let (sub, full) = asm.feed_packet(&p2).expect("assembled packet");
        assert_eq!(sub, SUBTYPE_GRAPH_SNAPSHOT);
        assert_eq!(full, b"abcdef");
    }

    #[test]
    fn in_assembler_rejects_offset_gaps_and_total_len_mismatch() {
        let make_pkt = |sub_type, is_last, total_len: i32, offset: i32, chunk: &[u8]| {
            let mut p = [0u8; FRAME_SIZE];
            p[1] = 0x55;
            p[2] = 0xAA;
            p[3] = DIR_IN;
            p[4] = sub_type;
            p[5] = is_last;
            p[8..12].copy_from_slice(&total_len.to_le_bytes());
            p[12..16].copy_from_slice(&offset.to_le_bytes());
            p[16..18].copy_from_slice(&(chunk.len() as u16).to_le_bytes());
            p[HEADER_LEN..HEADER_LEN + chunk.len()].copy_from_slice(chunk);
            p
        };

        // Non-zero offset without an active session is rejected.
        let mut asm = ShanlingAssembler::new();
        assert!(asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 0, 6, 3, b"def"))
            .is_none());

        // Offset gap inside a session resets and rejects.
        let mut asm = ShanlingAssembler::new();
        assert!(asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 0, 9, 0, b"abc"))
            .is_none());
        assert!(asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 0, 9, 6, b"ghi"))
            .is_none());
        // Session was reset; a clean stream still assembles.
        assert!(asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 0, 3, 0, b"abc"))
            .is_none());
        let (sub, full) = asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 1, 3, 0, b"abc"))
            .expect("clean single-chunk packet");
        assert_eq!((sub, full.as_slice()), (SUBTYPE_GRAPH_SNAPSHOT, b"abc".as_slice()));

        // totalLen changing mid-session is rejected.
        let mut asm = ShanlingAssembler::new();
        assert!(asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 0, 6, 0, b"abc"))
            .is_none());
        assert!(asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 1, 7, 3, b"def"))
            .is_none());

        // Last chunk ending before totalLen is rejected instead of returning truncated data.
        let mut asm = ShanlingAssembler::new();
        assert!(asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 0, 6, 0, b"abc"))
            .is_none());
        assert!(asm
            .feed_packet(&make_pkt(SUBTYPE_GRAPH_SNAPSHOT, 1, 6, 3, b"de"))
            .is_none());
    }

    #[test]
    fn cbor_decoder_and_graph_snapshot_parse_eh50_payload() {
        // Build a CBOR map matching PeqGraphData:
        // { "device": { "firmwareVersion": "1.2.3" },
        //   "nodes": [ { "id": "uac_peq", "type": "eq", "enabled": true,
        //                "meta": { "currentEqPresetModeId": "custom",
        //                          "eqPresetModes": [ { "id": "custom", "editable": true,
        //                            "config": [ { "index": 0, "type": "LOWSHELF", "freq": 105, "gain": 35, "q": 71 },
        //                                        { "index": 1, "type": "PEAKING", "freq": 1000, "gain": -25, "q": 150 } ] } ] } } ] }
        let mut cbor = Vec::new();
        encode_cbor_uint(&mut cbor, 5, 2); // root map (2 keys)
        encode_cbor_str(&mut cbor, "device");
        encode_cbor_uint(&mut cbor, 5, 1);
        encode_cbor_str(&mut cbor, "firmwareVersion");
        encode_cbor_str(&mut cbor, "1.2.3");

        encode_cbor_str(&mut cbor, "nodes");
        encode_cbor_uint(&mut cbor, 4, 1); // 1 node
        encode_cbor_uint(&mut cbor, 5, 4);
        encode_cbor_str(&mut cbor, "id");
        encode_cbor_str(&mut cbor, "uac_peq");
        encode_cbor_str(&mut cbor, "type");
        encode_cbor_str(&mut cbor, "eq");
        encode_cbor_str(&mut cbor, "enabled");
        cbor.push(0xF5); // true
        encode_cbor_str(&mut cbor, "meta");
        encode_cbor_uint(&mut cbor, 5, 2);
        encode_cbor_str(&mut cbor, "currentEqPresetModeId");
        encode_cbor_str(&mut cbor, "custom");
        encode_cbor_str(&mut cbor, "eqPresetModes");
        encode_cbor_uint(&mut cbor, 4, 1);
        encode_cbor_uint(&mut cbor, 5, 3);
        encode_cbor_str(&mut cbor, "id");
        encode_cbor_str(&mut cbor, "custom");
        encode_cbor_str(&mut cbor, "editable");
        cbor.push(0xF5);
        encode_cbor_str(&mut cbor, "config");
        encode_cbor_uint(&mut cbor, 4, 2); // 2 bands

        // Band 0
        encode_cbor_uint(&mut cbor, 5, 5);
        encode_cbor_str(&mut cbor, "index");
        encode_cbor_int(&mut cbor, 0);
        encode_cbor_str(&mut cbor, "type");
        encode_cbor_str(&mut cbor, "LOWSHELF");
        encode_cbor_str(&mut cbor, "freq");
        encode_cbor_int(&mut cbor, 105);
        encode_cbor_str(&mut cbor, "gain");
        encode_cbor_int(&mut cbor, 35);
        encode_cbor_str(&mut cbor, "q");
        encode_cbor_int(&mut cbor, 71);

        // Band 1
        encode_cbor_uint(&mut cbor, 5, 5);
        encode_cbor_str(&mut cbor, "index");
        encode_cbor_int(&mut cbor, 1);
        encode_cbor_str(&mut cbor, "type");
        encode_cbor_str(&mut cbor, "PEAKING");
        encode_cbor_str(&mut cbor, "freq");
        encode_cbor_int(&mut cbor, 1000);
        encode_cbor_str(&mut cbor, "gain");
        encode_cbor_int(&mut cbor, -25);
        encode_cbor_str(&mut cbor, "q");
        encode_cbor_int(&mut cbor, 150);

        let val = decode_cbor_to_json(&cbor).expect("CBOR decode");
        let (hw, _lim) = parse_graph_snapshot(&val, 31);
        assert_eq!(hw.firmware_version.as_deref(), Some("1.2.3"));
        assert!(hw.peq_enabled);
        assert_eq!(hw.bands.len(), 2);
        assert_eq!(hw.bands[0].filter_type, FilterType::LSQ);
        assert_eq!(hw.bands[0].freq, 105.0);
        assert!((hw.bands[0].gain - 3.5).abs() < 0.01);
        assert!((hw.bands[0].q - 0.71).abs() < 0.01);
        assert_eq!(hw.bands[1].filter_type, FilterType::PK);
        assert!((hw.bands[1].gain + 2.5).abs() < 0.01);
        assert!((hw.bands[1].q - 1.50).abs() < 0.01);

        // Verify quantization clamping (Q max = 10.0)
        let lim = EqLimits::default();
        assert_eq!(q_to_hid(16.0, lim.q_min, lim.q_max), 1000);
        assert_eq!(gain_to_hid(-15.0, lim.gain_min, lim.gain_max), -120);
        let cmd = format_set_band_command(&hw.bands[1], &lim);
        assert_eq!(cmd, "SET_NODE ID=uac_peq I=1 T=0 G=-25 F=1000 Q=150");
    }

    #[test]
    fn set_result_applied_validation_requires_expected_key_and_value() {
        let parse = |json: &str| parse_set_result(&serde_json::from_str(json).unwrap());

        // I key: presence is required for band writes.
        let band_ok = parse(r#"{"ok":true,"code":0,"applied":{"I":3}}"#);
        assert!(band_ok.ok);
        assert!(validate_set_result_applied(
            &band_ok,
            Some(AppliedExpectation { key: "I", value: None })
        )
        .is_ok());
        let band_missing = parse(r#"{"ok":true,"code":0,"applied":{"E":1}}"#);
        assert!(validate_set_result_applied(
            &band_missing,
            Some(AppliedExpectation { key: "I", value: None })
        )
        .is_err());
        let no_applied = parse(r#"{"ok":true,"code":0}"#);
        assert!(validate_set_result_applied(
            &no_applied,
            Some(AppliedExpectation { key: "I", value: None })
        )
        .is_err());

        // E key: value must match the requested enable state.
        let e_on = parse(r#"{"ok":true,"code":0,"applied":{"E":1}}"#);
        assert!(validate_set_result_applied(
            &e_on,
            Some(AppliedExpectation { key: "E", value: Some(1) })
        )
        .is_ok());
        assert!(validate_set_result_applied(
            &e_on,
            Some(AppliedExpectation { key: "E", value: Some(0) })
        )
        .is_err());
        let e_off = parse(r#"{"ok":true,"code":0,"applied":{"E":0}}"#);
        assert!(validate_set_result_applied(
            &e_off,
            Some(AppliedExpectation { key: "E", value: Some(0) })
        )
        .is_ok());
        assert!(validate_set_result_applied(
            &e_off,
            Some(AppliedExpectation { key: "E", value: Some(1) })
        )
        .is_err());
        // Boolean encoding is accepted as well.
        let e_bool = parse(r#"{"ok":true,"code":0,"applied":{"E":true}}"#);
        assert!(validate_set_result_applied(
            &e_bool,
            Some(AppliedExpectation { key: "E", value: Some(1) })
        )
        .is_ok());
        // Missing key fails; no expectation always passes.
        let empty = parse(r#"{"ok":true,"code":0,"applied":{}}"#);
        assert!(validate_set_result_applied(
            &empty,
            Some(AppliedExpectation { key: "E", value: Some(1) })
        )
        .is_err());
        assert!(validate_set_result_applied(&empty, None).is_ok());
    }

    #[test]
    fn probe_matches_p1_eh50_and_skips_media_keys() {
        let drv = ShanlingDriver::new();
        let make_hid = |vid, pid, product: Option<&str>, usage_page, out_len| HidDeviceInfo {
            path: "hid://test".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid,
            pid,
            version: 0,
            manufacturer: Some("Shanling".into()),
            product: product.map(String::from),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page,
            usage: 1,
            input_report_len: out_len,
            output_report_len: out_len,
            feature_report_len: 0,
            input_report_ids: vec![0x01],
            output_report_ids: vec![0x01],
        };

        let caps = drv
            .probe(&make_hid(0x20B1, 0x301F, Some("Shanling EH50"), 0xFF00, 64))
            .expect("EH50 should match");
        assert_eq!(caps.driver_id, "shanling");
        assert_eq!(caps.peq_bands, 31);
        assert_eq!(caps.peq_q_max, Some(10.0));
        assert!(caps.has_gain_mode);
        assert!(caps.has_medium_gain);
        assert!(caps.has_dac_filter);
        assert_eq!(caps.dac_filters.len(), 4);
        // Device index order is Min-Fast, Min-Slow, Lin-Fast, Lin-Slow (see `encode_shanling_filter`).
        assert_eq!(
            caps.dac_filters,
            vec![
                DacFilter::FastLL,
                DacFilter::SlowLL,
                DacFilter::FastPC,
                DacFilter::SlowPC
            ]
        );
        assert_eq!(caps.balance_max, Some(12));
        assert!(caps.has_led_switch);

        let p1_caps = drv
            .probe(&make_hid(0x2E3C, 0x5745, Some("Shanling P1"), 0xFF00, 64))
            .expect("P1 should match");
        assert_eq!(p1_caps.dac_filters, vec![DacFilter::NonOS, DacFilter::FastLL]);
        // Consumer control media keys must NOT match
        assert!(drv
            .probe(&make_hid(0x20B1, 0x301F, Some("Shanling EH50"), 0x000C, 64))
            .is_none());
        // Unrelated XMOS device on 0x20B1 must NOT match
        assert!(drv
            .probe(&make_hid(0x20B1, 0x3026, Some("Shanling UA3"), 0xFF00, 64))
            .is_none());
    }

    #[test]
    fn param_frame_checksum_and_in_demux_match_spec() {
        // sendCommand(2, 1) -> Medium gain; checksum covers buf[1..40] (excludes Report ID 0x03)
        let frame = build_param_frame(PARAM_CMD_GAIN, encode_shanling_gain(GainMode::Medium));
        assert_eq!(frame.len(), 41);
        assert_eq!(&frame[0..6], &[0x03, 0xAA, 0x55, 0x10, 0x02, 0x01]);
        let expected_sum = !(0xAAu8
            .wrapping_add(0x55)
            .wrapping_add(0x10)
            .wrapping_add(0x02)
            .wrapping_add(0x01));
        assert_eq!(frame[40], expected_sum);

        // Negative balance (-6) encoded as two's-complement byte 0xFA
        let bal_frame = build_param_frame(PARAM_CMD_BALANCE, (-6i8) as u8);
        assert_eq!(bal_frame[5], 0xFA);

        // Demux all 3 IN packet kinds cleanly
        assert_eq!(demux_in_packet(&[0x03, 0x00, 0x00, 0x01]), Some(ShanlingInPacket::Ready));
        let mut peq_pkt = [0u8; 64];
        peq_pkt[1] = 0x55;
        peq_pkt[2] = 0xAA;
        peq_pkt[3] = DIR_IN;
        peq_pkt[4] = SUBTYPE_SET_RESULT;
        assert_eq!(
            demux_in_packet(&peq_pkt),
            Some(ShanlingInPacket::PeqFrame {
                sub_type: SUBTYPE_SET_RESULT
            })
        );

        let mut g1_pkt = [0u8; 41];
        g1_pkt[0] = 0x03;
        g1_pkt[1] = 0xAA;
        g1_pkt[2] = 0x55;
        g1_pkt[3] = 33; // 32 + group 1
        g1_pkt[4] = 65; // volume 65
        g1_pkt[5] = 1; // Medium gain
        g1_pkt[6] = 2; // EH50 filter index 2 (Linear phase Fast) -> FastPC
        g1_pkt[7] = (-5i8) as u8; // balance -5
        assert_eq!(
            demux_in_packet(&g1_pkt),
            Some(ShanlingInPacket::ParamGroup { group: 1 })
        );
        let parsed = parse_param_group1(&g1_pkt, true).expect("group 1 parsed");
        assert_eq!(parsed.volume, 65);
        assert_eq!(parsed.gain_mode, GainMode::Medium);
        assert_eq!(parsed.dac_filter, DacFilter::FastPC);
        assert_eq!(parsed.dac_balance, -5);
    }

    #[test]
    fn param_frame_variants_differ_only_in_report_id_and_flag() {
        let p1 = build_param_frame_variant(PARAM_CMD_GAIN, 2, ParamVariant::P1);
        let legacy = build_param_frame_variant(PARAM_CMD_GAIN, 2, ParamVariant::Legacy41);
        // 骨架完全一致
        assert_eq!(p1[1..6], legacy[1..6]);
        assert_eq!(p1[7..40], legacy[7..40]);
        // 只差两个常量
        assert_eq!(p1[0], 0x03);
        assert_eq!(p1[6], 0x00);
        assert_eq!(legacy[0], 0x01);
        assert_eq!(legacy[6], 0x01);
        // 校验覆盖 [1..39]，即报告 ID 不参与、但标志位 [6] 参与
        assert_eq!(p1[40], sys_check_sum(&p1[1..40]));
        assert_eq!(legacy[40], sys_check_sum(&legacy[1..40]));
        assert_ne!(
            p1[40], legacy[40],
            "标志位 [6] 参与校验，因此两个变体的校验值必然不同"
        );
        // 旧签名等价于 P1 变体
        assert_eq!(build_param_frame(PARAM_CMD_GAIN, 2), p1);
    }

    #[test]
    fn bgen_packets_and_legacy41_dispatch_match_eddict_bytecode() {
        // B-Gen 8-byte C7 A3 frames (EH3Manager / H0Manager / H7Manager)
        assert_eq!(
            build_bgen_query(BGEN_CMD_QUERY_G1),
            [0xC7, 0xA3, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_bgen_write(BGEN_CMD_GAIN, 2),
            [0xC7, 0xA3, 0x03, 0x02, 0x00, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_bgen_balance(-5),
            [0xC7, 0xA3, 0x04, 5, 0, 0, 0, 0]
        );
        assert_eq!(
            build_bgen_balance(7),
            [0xC7, 0xA3, 0x04, 0, 7, 0, 0, 0]
        );

        // Parse raw 8-byte and HID Report-0 9-byte C7 F0 replies
        let raw_g1 = [0xC7, 0xF0, 48, 2, 1, 0, 4, 0];
        let parsed = parse_bgen_group1(&raw_g1).expect("raw C7 F0");
        assert_eq!(parsed.volume, 48);
        assert_eq!(parsed.filter_idx, 2);
        assert_eq!(parsed.gain_raw, 1);
        assert_eq!(parsed.balance, 4);

        let hid_g1 = [0x00, 0xC7, 0xF0, 60, 4, 2, 6, 0, 0];
        let parsed_hid = parse_bgen_group1(&hid_g1).expect("hid report-0 C7 F0");
        assert_eq!(parsed_hid.balance, -6);
        assert_eq!(parse_bgen_group1(&[0xC7, 0xF1, 0, 0, 0, 0, 0, 0]), None);

        // Legacy41 group 3 parsing across UA6 / UA6 II / UA7 / ONIX XI2
        // APK: UA6 reads pkt[4], UA6 II reads pkt[5] (swapped relative to the old mapping).
        let ua6_g3 = [0x01, 0xAA, 0x55, 35, 1, 0, 0, 0, 0];
        assert_eq!(
            parse_legacy41_group3(&ua6_g3, Legacy41Model::Ua6),
            Some(Legacy41Group3 { work_mode: Some(DacWorkMode::ClassH), dre_enabled: None })
        );
        let ua6_g3_reverse = [0x01, 0xAA, 0x55, 35, 0, 1, 0, 0, 0];
        assert_eq!(
            parse_legacy41_group3(&ua6_g3_reverse, Legacy41Model::Ua6),
            Some(Legacy41Group3 { work_mode: Some(DacWorkMode::ClassAB), dre_enabled: None })
        );
        let ua6ii_g3 = [0x01, 0xAA, 0x55, 35, 0, 1, 0, 0, 0];
        assert_eq!(
            parse_legacy41_group3(&ua6ii_g3, Legacy41Model::Ua6II),
            Some(Legacy41Group3 { work_mode: Some(DacWorkMode::ClassH), dre_enabled: None })
        );
        let ua6ii_g3_reverse = [0x01, 0xAA, 0x55, 35, 1, 0, 0, 0, 0];
        assert_eq!(
            parse_legacy41_group3(&ua6ii_g3_reverse, Legacy41Model::Ua6II),
            Some(Legacy41Group3 { work_mode: Some(DacWorkMode::ClassAB), dre_enabled: None })
        );
        let xi2_g3 = [0x01, 0xAA, 0x55, 35, 0, 0, 1, 1, 0];
        assert_eq!(
            parse_legacy41_group3(&xi2_g3, Legacy41Model::OnixXi2),
            Some(Legacy41Group3 { work_mode: Some(DacWorkMode::ClassH), dre_enabled: Some(true) })
        );

        // Shared 20B1:301F strict disambiguation (no collisions!)
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling EH3"), Some(BGenModel::Eh3));
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling H2"), Some(BGenModel::H2));
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "ONIX XP10"), Some(BGenModel::OnixXp10));
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "ONIX XP1"), Some(BGenModel::OnixXp1));
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling EH50"), None);
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling EH2"), None);
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling UA1s"), None);
    }

    #[test]
    fn eh50_filter_index_order_matches_apk_strings() {
        // Ground truth (resolved from resources.arsc):
        //   0 Minimum phase Fast, 1 Minimum phase Slow,
        //   2 Linear phase Fast,  3 Linear phase Slow
        let expected = [
            (DacFilter::FastLL, 0u8),
            (DacFilter::SlowLL, 1),
            (DacFilter::FastPC, 2),
            (DacFilter::SlowPC, 3),
        ];
        for (filter, idx) in expected {
            assert_eq!(
                encode_shanling_filter(filter, true),
                idx,
                "{filter:?} must map to EH50 index {idx}"
            );
            assert_eq!(
                decode_shanling_filter(idx, true),
                filter,
                "EH50 index {idx} must decode to {filter:?}"
            );
        }
        // Round-trip for every enum value (EH50 has no NOS; it collapses to one entry).
        for filter in [
            DacFilter::FastLL,
            DacFilter::SlowLL,
            DacFilter::FastPC,
            DacFilter::SlowPC,
            DacFilter::NonOS,
        ] {
            let idx = encode_shanling_filter(filter, true);
            assert!(idx <= 3);
            let back = decode_shanling_filter(idx, true);
            assert_eq!(encode_shanling_filter(back, true), idx);
        }
        // P1-family (non-EH50) only exposes NOS / oversampling.
        assert_eq!(encode_shanling_filter(DacFilter::NonOS, false), 0);
        assert_eq!(encode_shanling_filter(DacFilter::FastLL, false), 1);
        assert_eq!(decode_shanling_filter(0, false), DacFilter::NonOS);
    }
