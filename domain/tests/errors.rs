use auuki_domain::{parse_zwo, ParseError};

#[test]
fn malformed_documents_return_typed_errors() {
    assert!(matches!(
        parse_zwo("<workout_file><workout>"),
        Err(ParseError::Xml(_))
    ));

    let unsupported =
        r#"<workout_file><workout><Sprint Duration="10" Power="2"/></workout></workout_file>"#;
    assert!(matches!(
        parse_zwo(unsupported),
        Err(ParseError::UnsupportedElement { .. })
    ));

    let short_ramp = r#"<workout_file><workout><Warmup Duration="5" PowerLow="0.3" PowerHigh="0.6"/></workout></workout_file>"#;
    assert!(matches!(
        parse_zwo(short_ramp),
        Err(ParseError::InvalidDuration { .. })
    ));
}
