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
