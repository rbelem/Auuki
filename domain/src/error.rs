use crate::xml;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    /// The document is not well-formed XML.
    Xml(xml::XmlError),
    /// A required container element is absent.
    MissingElement(&'static str),
    /// A required attribute is absent.
    MissingAttribute {
        element: String,
        attribute: &'static str,
    },
    /// An attribute is present but not a finite number.
    InvalidNumber {
        element: String,
        attribute: String,
        value: String,
    },
    /// A duration is negative, too short to slice, or otherwise unusable.
    InvalidDuration {
        element: String,
        value: String,
        reason: &'static str,
    },
    /// A list attribute such as Sim or Track has the wrong shape.
    InvalidAttribute {
        element: String,
        attribute: String,
        reason: &'static str,
    },
    /// The workout element has no Rust representation.
    UnsupportedElement { element: String },
    /// The element carries no power, slope, cadence or heart-rate target.
    UnsupportedTarget { element: String },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Xml(error) => write!(f, "{error}"),
            Self::MissingElement(name) => write!(f, "missing <{name}> element"),
            Self::MissingAttribute { element, attribute } => {
                write!(f, "<{element}> is missing the {attribute} attribute")
            }
            Self::InvalidNumber {
                element,
                attribute,
                value,
            } => write!(
                f,
                "<{element}> {attribute}=\"{value}\" is not a finite number"
            ),
            Self::InvalidDuration {
                element,
                value,
                reason,
            } => write!(f, "<{element}> Duration=\"{value}\" is invalid: {reason}"),
            Self::InvalidAttribute {
                element,
                attribute,
                reason,
            } => write!(f, "<{element}> {attribute} is invalid: {reason}"),
            Self::UnsupportedElement { element } => {
                write!(f, "<{element}> is not a supported workout element")
            }
            Self::UnsupportedTarget { element } => {
                write!(f, "<{element}> has no usable target")
            }
        }
    }
}

impl std::error::Error for ParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Xml(error) => Some(error),
            _ => None,
        }
    }
}

impl From<xml::XmlError> for ParseError {
    fn from(error: xml::XmlError) -> Self {
        Self::Xml(error)
    }
}

/// Why a typed workout could not become a ZWO document.
#[derive(Debug, Clone, PartialEq)]
pub enum WriteError {
    /// The element has no ZWO representation, such as a heart-rate target.
    UnsupportedTarget { element: String },
    /// The duration cannot be expressed by the element it sits in.
    UnsupportedDuration { element: String },
    /// A value the typed model allows but a ZWO document cannot carry.
    InvalidValue { element: String, reason: String },
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedTarget { element } => {
                write!(f, "<{element}> has no ZWO target encoding")
            }
            Self::UnsupportedDuration { element } => {
                write!(f, "<{element}> has no ZWO duration encoding")
            }
            Self::InvalidValue { element, reason } => {
                write!(f, "<{element}> cannot be written: {reason}")
            }
        }
    }
}

impl std::error::Error for WriteError {}
