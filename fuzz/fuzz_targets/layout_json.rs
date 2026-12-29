//! bayan-lab-layout's reader of the layout JSON (LAB-003), `Layout::from_json`, on arbitrary text: serde_json's parser, the layout's types with their fixed-precision lengths, and the rules of `Layout::check`. bayan-lab refuses a file that is not UTF-8 before it reads it, so such an input is left out. For every input: reading the same text again gives the same result; and a layout it accepts passes `check` again, and its JSON reads back as the same layout and is written as the same bytes again.

#![no_main]

use bayan_lab_layout::layout::Layout;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let read = Layout::from_json(text);
    assert_eq!(Layout::from_json(text), read);
    let Ok(layout) = read else {
        return;
    };
    layout.check().unwrap();
    let json = layout.to_json().unwrap();
    let again = Layout::from_json(&json).unwrap();
    assert_eq!(again, layout);
    assert_eq!(again.to_json().unwrap(), json);
});
