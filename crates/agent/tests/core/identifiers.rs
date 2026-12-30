//! Ids that a file system could mix up.

/// Ids that a path normalizer or a file system without small and large letters would treat as one.
pub const COLLIDING: [&str; 19] = [
    "customer-42",
    "customer-42/",
    "customer-42//",
    "customer-42\\",
    "customer-42\\\\",
    "/customer-42",
    "//customer-42",
    " customer-42",
    "customer-42 ",
    " customer-42 ",
    "\tcustomer-42",
    "customer-42/.",
    "./customer-42",
    "customer-42/..",
    "Customer-42",
    "CUSTOMER-42",
    "cUsToMeR-42",
    "a",
    "A",
];

/// Ids that cannot be a file name as they are.
pub const UNSAFE: [&str; 25] = [
    "",
    ".",
    "..",
    ".hidden",
    "trailing.",
    "trailing ",
    "CON",
    "con",
    "CON.txt",
    "NUL.log",
    "LPT1",
    "COM\u{b9}",
    "with\nnewline",
    "with\0null",
    "caf\u{e9}",
    "cafe\u{301}",
    "\u{65e5}\u{672c}\u{8a9e}",
    "a/b",
    "a\\b",
    "a:b",
    "a*b",
    "a b",
    "UID1",
    "Session-1",
    "0198F0C5-1A2B-7C3D-8E4F-5A6B7C8D9E0F",
];

/// Ids that stay as they are.
pub fn safe() -> Vec<String> {
    let ids = [
        "customer-42",
        "customer_42",
        "customer.42",
        "0",
        "a",
        "0198f0c5-1a2b-7c3d-8e4f-5a6b7c8d9e0f",
        "session-1",
        "console",
        "cont",
    ];
    let long = "x".repeat(200);
    ids.into_iter().map(str::to_owned).chain([long]).collect()
}
