//! Speech: write down what somebody says, and read a text aloud.

mod join;
mod kind;
mod listen;
mod listen_layers;
mod speak;
mod speak_layers;

pub use kind::SpeechUpdateKind;
pub use listen::{
    SpeechToTextClient, SpeechToTextOptions, SpeechToTextRequest, SpeechToTextResponse,
    SpeechToTextStream, SpeechToTextUpdate,
};
pub use speak::{
    TextToSpeechClient, TextToSpeechOptions, TextToSpeechRequest, TextToSpeechResponse,
    TextToSpeechStream, TextToSpeechUpdate,
};
