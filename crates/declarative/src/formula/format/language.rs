//! How a language writes dates and numbers. The words and forms are the ones of .NET.

/// The words of a language, with a space between them. A week starts with Sunday.
struct Names {
    months: &'static str,
    short_months: &'static str,
    days: &'static str,
    short_days: &'static str,
}

/// A language with its region.
#[derive(Clone, Copy)]
pub(in crate::formula) struct Language {
    names: &'static Names,
    /// Formats of a date, in the form that `Text` reads.
    pub short_date: &'static str,
    pub long_date: &'static str,
    pub short_time: &'static str,
    pub long_time: &'static str,
    /// Between three digits.
    pub group: &'static str,
    pub decimal: char,
    /// The money of the region. Empty for a language without a region.
    pub currency: &'static str,
    /// Before and after noon.
    pub halves: [&'static str; 2],
    pub is_month_first: bool,
}

impl Language {
    /// The language of a tag, for example `de-CH` or `de`. Capital letters do not count.
    pub(in crate::formula) fn find(tag: &str) -> Option<Self> {
        let tag = tag.to_ascii_lowercase();
        let (language, has_region) = match tag.as_str() {
            "en" | "en-us" => (AMERICAN, tag.len() > 2),
            "en-gb" => (BRITISH, true),
            "de" | "de-de" => (european(&GERMAN, "€", GERMAN_DATE), tag.len() > 2),
            "de-ch" => (swiss(&GERMAN, GERMAN_DATE), true),
            "de-at" => {
                let german = european(&AUSTRIAN, "€", GERMAN_DATE);
                let group = "\u{a0}";
                (Self { group, ..german }, true)
            }
            "fr" | "fr-fr" => {
                let french = european(&FRENCH, "€", "dddd d mmmm yyyy");
                let (short_date, group) = ("dd/mm/yyyy", "\u{202f}");
                let french = Self {
                    short_date,
                    group,
                    ..french
                };
                (french, tag.len() > 2)
            }
            "fr-ch" => (swiss(&FRENCH, ROMAN_DATE), true),
            "it" | "it-it" => {
                let italian = european(&ITALIAN, "€", "dddd d mmmm yyyy");
                let short_date = "dd/mm/yyyy";
                (
                    Self {
                        short_date,
                        ..italian
                    },
                    tag.len() > 2,
                )
            }
            "it-ch" => (swiss(&ITALIAN, ROMAN_DATE), true),
            "es" | "es-es" => (SPAIN, tag.len() > 2),
            "pt" | "pt-br" => (iberian(&BRAZILIAN, "R$", "."), tag.len() > 2),
            "pt-pt" => (iberian(&PORTUGUESE, "€", "\u{a0}"), true),
            "nl" | "nl-nl" => {
                let dutch = european(&DUTCH, "€", "dddd d mmmm yyyy");
                let short_date = "dd-mm-yyyy";
                (
                    Self {
                        short_date,
                        ..dutch
                    },
                    tag.len() > 2,
                )
            }
            _ => return None,
        };
        let currency = if has_region { language.currency } else { "" };
        Some(Self {
            currency,
            ..language
        })
    }

    /// The name of a month from 1.
    pub(super) fn month(self, month: i8, is_short: bool) -> &'static str {
        let names = if is_short {
            self.names.short_months
        } else {
            self.names.months
        };
        word(names, month - 1)
    }

    /// The name of a day, from 0 for Sunday.
    pub(super) fn day(self, day: i8, is_short: bool) -> &'static str {
        let names = if is_short {
            self.names.short_days
        } else {
            self.names.days
        };
        word(names, day)
    }

    /// The month with this name, from 1. The point of a short form can be missing.
    pub(super) fn month_of(self, name: &str) -> Option<i8> {
        place(self.names.months, name)
            .or_else(|| place(self.names.short_months, name))
            .map(|place| place + 1)
    }

    /// The day with this name, from 0 for Sunday.
    pub(super) fn day_of(self, name: &str) -> Option<i8> {
        place(self.names.days, name).or_else(|| place(self.names.short_days, name))
    }
}

fn word(names: &'static str, place: i8) -> &'static str {
    let place = usize::try_from(place).unwrap_or_default();
    names.split(' ').nth(place).unwrap_or_default()
}

fn place(names: &str, name: &str) -> Option<i8> {
    let mut names = names.split(' ');
    let place = names.position(|known| {
        // The reader sees `segunda-feira` as two words.
        let known = known.split(['.', '-']).next().unwrap_or(known);
        known.to_lowercase() == name
    })?;
    i8::try_from(place).ok()
}

/// The language of the formulas themselves, and of `Text` without another one.
pub(in crate::formula) const AMERICAN: Language = Language {
    names: &ENGLISH,
    short_date: "m/d/yyyy",
    long_date: "dddd, mmmm d, yyyy",
    short_time: "h:mm AM/PM",
    long_time: "h:mm:ss AM/PM",
    group: ",",
    decimal: '.',
    currency: "$",
    halves: ["AM", "PM"],
    is_month_first: true,
};

const BRITISH: Language = Language {
    short_date: "dd/mm/yyyy",
    long_date: "dddd, d mmmm yyyy",
    short_time: "hh:mm",
    long_time: "hh:mm:ss",
    currency: "£",
    halves: ["am", "pm"],
    is_month_first: false,
    ..AMERICAN
};

const SPAIN: Language = Language {
    names: &SPANISH,
    short_date: "d/m/yyyy",
    long_date: "dddd, d \"de\" mmmm \"de\" yyyy",
    short_time: "h:mm",
    long_time: "h:mm:ss",
    halves: ["a. m.", "p. m."],
    ..european(&SPANISH, "€", "")
};

const GERMAN_DATE: &str = "dddd, d. mmmm yyyy";
const ROMAN_DATE: &str = "dddd, d mmmm yyyy";

/// `1.234,50` and `05.01.2024`.
const fn european(
    names: &'static Names,
    currency: &'static str,
    long_date: &'static str,
) -> Language {
    Language {
        names,
        short_date: "dd.mm.yyyy",
        long_date,
        group: ".",
        decimal: ',',
        currency,
        halves: ["AM", "PM"],
        ..BRITISH
    }
}

/// `1'234.50` and `05.01.2024`.
const fn swiss(names: &'static Names, long_date: &'static str) -> Language {
    Language {
        group: "'",
        decimal: '.',
        ..european(names, "CHF", long_date)
    }
}

const fn iberian(names: &'static Names, currency: &'static str, group: &'static str) -> Language {
    Language {
        short_date: "dd/mm/yyyy",
        group,
        ..european(names, currency, SPAIN.long_date)
    }
}

const ENGLISH: Names = Names {
    months: "January February March April May June July August September October November December",
    short_months: "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec",
    days: "Sunday Monday Tuesday Wednesday Thursday Friday Saturday",
    short_days: "Sun Mon Tue Wed Thu Fri Sat",
};

const GERMAN: Names = Names {
    months: "Januar Februar März April Mai Juni Juli August September Oktober November Dezember",
    short_months: "Jan Feb Mär Apr Mai Jun Jul Aug Sep Okt Nov Dez",
    days: "Sonntag Montag Dienstag Mittwoch Donnerstag Freitag Samstag",
    short_days: "So Mo Di Mi Do Fr Sa",
};

const AUSTRIAN: Names = Names {
    months: "Jänner Februar März April Mai Juni Juli August September Oktober November Dezember",
    short_months: "Jän Feb Mär Apr Mai Jun Jul Aug Sep Okt Nov Dez",
    days: "Sonntag Montag Dienstag Mittwoch Donnerstag Freitag Samstag",
    short_days: "So Mo Di Mi Do Fr Sa",
};

const FRENCH: Names = Names {
    months: "janvier février mars avril mai juin juillet août septembre octobre novembre décembre",
    short_months: "janv. févr. mars avr. mai juin juil. août sept. oct. nov. déc.",
    days: "dimanche lundi mardi mercredi jeudi vendredi samedi",
    short_days: "dim. lun. mar. mer. jeu. ven. sam.",
};

const ITALIAN: Names = Names {
    months: "gennaio febbraio marzo aprile maggio giugno luglio agosto settembre ottobre novembre dicembre",
    short_months: "gen feb mar apr mag giu lug ago set ott nov dic",
    days: "domenica lunedì martedì mercoledì giovedì venerdì sabato",
    short_days: "dom lun mar mer gio ven sab",
};

const SPANISH: Names = Names {
    months: "enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre",
    short_months: "ene feb mar abr may jun jul ago sept oct nov dic",
    days: "domingo lunes martes miércoles jueves viernes sábado",
    short_days: "dom lun mar mié jue vie sáb",
};

const PORTUGUESE: Names = Names {
    months: "janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro",
    short_months: "jan. fev. mar. abr. mai. jun. jul. ago. set. out. nov. dez.",
    days: "domingo segunda-feira terça-feira quarta-feira quinta-feira sexta-feira sábado",
    short_days: "domingo segunda terça quarta quinta sexta sábado",
};

const BRAZILIAN: Names = Names {
    months: "janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro",
    short_months: "jan. fev. mar. abr. mai. jun. jul. ago. set. out. nov. dez.",
    days: "domingo segunda-feira terça-feira quarta-feira quinta-feira sexta-feira sábado",
    short_days: "dom. seg. ter. qua. qui. sex. sáb.",
};

const DUTCH: Names = Names {
    months: "januari februari maart april mei juni juli augustus september oktober november december",
    short_months: "jan feb mrt apr mei jun jul aug sep okt nov dec",
    days: "zondag maandag dinsdag woensdag donderdag vrijdag zaterdag",
    short_days: "zo ma di wo do vr za",
};
