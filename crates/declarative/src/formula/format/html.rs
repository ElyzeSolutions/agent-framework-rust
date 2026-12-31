//! Texts for a web page, and the text of one.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

/// How many times [`plain`] reads its text.
pub(in crate::formula) const STEPS: usize = STAGES.len() + 1;

/// The names of the characters from 160 to 255.
const LATIN: &str = "\
    nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute \
    micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute Acirc Atilde Auml Aring \
    AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml \
    times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil \
    egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash \
    ugrave uacute ucirc uuml yacute thorn yuml";

/// All other names, each with its number.
const OTHERS: &str = "\
    quot 34 amp 38 lt 60 gt 62 OElig 338 oelig 339 Scaron 352 scaron 353 Yuml 376 fnof 402 circ 710 tilde 732 \
    Alpha 913 Beta 914 Gamma 915 Delta 916 Epsilon 917 Zeta 918 Eta 919 Theta 920 Iota 921 Kappa 922 Lambda 923 Mu \
    924 Nu 925 Xi 926 Omicron 927 Pi 928 Rho 929 Sigma 931 Tau 932 Upsilon 933 Phi 934 Chi 935 Psi 936 Omega 937 \
    alpha 945 beta 946 gamma 947 delta 948 epsilon 949 zeta 950 eta 951 theta 952 iota 953 kappa 954 lambda 955 mu \
    956 nu 957 xi 958 omicron 959 pi 960 rho 961 sigmaf 962 sigma 963 tau 964 upsilon 965 phi 966 chi 967 psi 968 \
    omega 969 thetasym 977 upsih 978 piv 982 ensp 8194 emsp 8195 thinsp 8201 zwnj 8204 zwj 8205 lrm 8206 rlm 8207 \
    ndash 8211 mdash 8212 lsquo 8216 rsquo 8217 sbquo 8218 ldquo 8220 rdquo 8221 bdquo 8222 dagger 8224 Dagger \
    8225 bull 8226 hellip 8230 permil 8240 prime 8242 Prime 8243 lsaquo 8249 rsaquo 8250 oline 8254 frasl 8260 \
    euro 8364 image 8465 weierp 8472 real 8476 trade 8482 alefsym 8501 larr 8592 uarr 8593 rarr 8594 darr 8595 \
    harr 8596 crarr 8629 lArr 8656 uArr 8657 rArr 8658 dArr 8659 hArr 8660 forall 8704 part 8706 exist 8707 empty \
    8709 nabla 8711 isin 8712 notin 8713 ni 8715 prod 8719 sum 8721 minus 8722 lowast 8727 radic 8730 prop 8733 \
    infin 8734 ang 8736 and 8743 or 8744 cap 8745 cup 8746 int 8747 there4 8756 sim 8764 cong 8773 asymp 8776 ne \
    8800 equiv 8801 le 8804 ge 8805 sub 8834 sup 8835 nsub 8836 sube 8838 supe 8839 oplus 8853 otimes 8855 perp \
    8869 sdot 8901 lceil 8968 rceil 8969 lfloor 8970 rfloor 8971 lang 9001 rang 9002 loz 9674 spades 9824 clubs \
    9827 hearts 9829 diams 9830 apos 39";

/// What `PlainText` takes out, one after the other, and what it puts there. The expressions are the ones of `PowerFx`.
const STAGES: [(&str, &str); 8] = [
    (r"<\s*(header)[\s\S]*?>[\s\S]*?<\s*/\s*(header)\s*>", ""),
    (r"<\s*(script)[\s\S]*?>[\s\S]*?<\s*/\s*(script)\s*>", ""),
    (r"<\s*(style)[\s\S]*?>[\s\S]*?<\s*/\s*(style)\s*>", ""),
    (r"<!--[\s\S]*?--\s*>", ""),
    (r"<\s*(td)[\s\S]*?/{0,1}>", ""),
    (r"<\s*(br|li)((\s+[\s\S]*?)|(\s*/\s*))?>", "\n"),
    (r"<\s*(div|p|tr)((\s+[\s\S]*?)|(\s*/\s*))?>", "\n\n"),
    (r"<[^>]*>", ""),
];

static EXPRESSIONS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    let stages = STAGES.iter().map(|(tag, text)| {
        #[expect(
            clippy::expect_used,
            reason = "the expressions are constants, and a test runs each one"
        )]
        let tag = Regex::new(&format!("(?i){tag}")).expect("a constant expression");
        (tag, *text)
    });
    stages.collect()
});

static NAMES: LazyLock<HashMap<&str, char>> = LazyLock::new(|| {
    let latin = LATIN.split_whitespace().zip('\u{a0}'..);
    let mut names: HashMap<_, _> = latin.collect();
    let mut others = OTHERS.split_whitespace();
    while let (Some(name), Some(number)) = (others.next(), others.next()) {
        names.extend(
            number
                .parse()
                .ok()
                .and_then(char::from_u32)
                .map(|c| (name, c)),
        );
    }
    names
});

/// Writes the characters that a web page reads as something else in another way.
pub(in crate::formula) fn encode(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&#39;"),
            '&' => result.push_str("&amp;"),
            '\u{a0}'..='\u{ff}' | '\u{10000}'.. => {
                result.push_str("&#");
                result.push_str(&u32::from(c).to_string());
                result.push(';');
            }
            c => result.push(c),
        }
    }
    result
}

/// The text of a web page without its tags.
pub(in crate::formula) fn plain(text: &str) -> String {
    let mut text = Cow::Borrowed(text.trim());
    for (tag, replacement) in EXPRESSIONS.iter() {
        if let Cow::Owned(next) = tag.replace_all(&text, *replacement) {
            text = Cow::Owned(next);
        }
    }
    decode(&text).trim().to_owned()
}

/// Reads `&amp;`, `&#38;` and `&#x26;`. Everything else stays as it is.
fn decode(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        result.push_str(before);
        let end = after.find([';', '&']);
        let found = end.and_then(|end| {
            let (name, after) = after.split_at_checked(end)?;
            Some((character(name)?, after.strip_prefix(';')?))
        });
        rest = if let Some((c, after)) = found {
            result.push(c);
            after
        } else {
            result.push('&');
            after
        };
    }
    result + rest
}

fn character(name: &str) -> Option<char> {
    let Some(number) = name.strip_prefix('#') else {
        return NAMES.get(name).copied();
    };
    let (digits, base) = match number.strip_prefix(['x', 'X']) {
        Some(digits) => (digits, 16),
        None => (number, 10),
    };
    let is_number = digits.starts_with(|c: char| c.is_digit(base));
    let number = is_number.then(|| u32::from_str_radix(digits, base).ok());
    char::from_u32(number.flatten()?)
}
