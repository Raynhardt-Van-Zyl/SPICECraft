//! Errors of the passes that read a document. A document has no line numbers,
//! so these passes only say which of its cards was at fault. The
//! [origin](crate::parser::parser::origin) turns that into a source and a line.
use crate::SpicError;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Place {
    /// A top-level device by its position in the document.
    Component(usize),
    Definition {
        name: String,
        /// Position in the body, or none for the `.SUBCKT` card.
        card: Option<usize>,
        /// Path of the device or call that needed the card.
        instance: Option<String>,
    },
    /// An `.IC` voltage by its position in the document.
    InitialVoltage(usize),
    /// The last `.PARAM` card that sets this name.
    Parameter(String),
    Temperature,
    /// The device whose path the message quotes first.
    QuotedDevice,
    /// The first top-level device that uses a name which the message quotes.
    UserOfQuoted,
}

/// The result of a pass that knows which card it reads.
pub(crate) type Checked<T> = std::result::Result<T, Fault>;

#[derive(Debug)]
pub(crate) struct Fault {
    pub(crate) error: SpicError,
    pub(crate) place: Option<Box<Place>>,
    /// A model that the place uses, and its parameter at fault.
    pub(crate) model: Option<(String, String)>,
}

impl Fault {
    /// Name the card, unless a pass closer to the error did so.
    pub(crate) fn at(mut self, place: impl FnOnce() -> Option<Place>) -> Self {
        if self.place.is_none() {
            self.place = place().map(Box::new);
        }
        self
    }

    /// Name the parameter of a model that is at fault.
    pub(crate) fn in_model(mut self, name: &str, key: &str) -> Self {
        self.model = Some((name.to_owned(), key.to_owned()));
        self
    }
}

impl From<SpicError> for Fault {
    fn from(error: SpicError) -> Self {
        Self {
            error,
            place: None,
            model: None,
        }
    }
}

impl From<Fault> for SpicError {
    fn from(fault: Fault) -> Self {
        fault.error
    }
}
