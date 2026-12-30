//! The input methods Windows comes with: Japanese, Pinyin, Wubi, Bopomofo, Changjie, Quick and Korean.
//! Every page is a table of options (`options`), each with the registry value (or entry of
//! Windows' privacy settings store) that the input method itself reads. The values were read
//! out of Windows' own settings code. `changed` tells the running input methods.
use super::accounts_time::{add_input, cap_tag, job, languages, pg, reg_set, set_dword, set_languages, tool_path, windows, Job};
use super::*;
use crate::dialogs;
use core::ffi::c_void;
use std::ptr::{null, null_mut};

const JA: u8 = 0;
const PINYIN: u8 = 1;
const WUBI: u8 = 2;
const BOPOMOFO: u8 = 3;
const CHANGJIE: u8 = 4;
const QUICK: u8 = 5;
const KOREAN: u8 = 6;
/// Sub-pages of Pinyin.
const FUZZY: u8 = 7;
const LEXICON: u8 = 8;

struct Ime {
    name: &'static str,
    key: &'static str,
    /// Of the `ms-settings:` address.
    uri: &'static str,
    /// Language list entry, and any language it can be added to.
    tag: &'static str,
    langs: &'static [&'static str],
    id: &'static str,
}
const ZH_CN: &[&str] = &["zh-hans", "zh-cn", "zh-sg"];
const ZH_TW: &[&str] = &["zh-hant", "zh-tw", "zh-hk", "zh-mo"];
const IMES: [Ime; 7] = [
    Ime { name: "Microsoft IME (Japanese)", key: "Ime/Japanese", uri: "regionlanguage-jpnime", tag: "ja", langs: &["ja"], id: "0411:{03B5835F-F03C-411B-9CE2-AA23E1171E36}{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}" },
    Ime { name: "Microsoft Pinyin", key: "Ime/Pinyin", uri: "regionlanguage-chsime-pinyin", tag: "zh-Hans-CN", langs: ZH_CN, id: "0804:{81D4E9C9-1D3B-41BC-9E6C-4B40BF79E35E}{FA550B04-5AD7-411F-A5AC-CA038EC515D7}" },
    Ime { name: "Microsoft Wubi", key: "Ime/Wubi", uri: "regionlanguage-chsime-wubi", tag: "zh-Hans-CN", langs: ZH_CN, id: "0804:{6A498709-E00B-4C45-A018-8F9E4081AE40}{82590C13-F4DD-44F4-BA1D-8667246FDF8E}" },
    Ime { name: "Microsoft Bopomofo", key: "Ime/Bopomofo", uri: "regionlanguage-bpmfime", tag: "zh-Hant-TW", langs: ZH_TW, id: "0404:{B115690A-EA02-48D5-A231-E3578D2FDF80}{B2F9C502-1742-11D4-9790-0080C882687E}" },
    Ime { name: "Microsoft Changjie", key: "Ime/Changjie", uri: "regionlanguage-cangjieime", tag: "zh-Hant-TW", langs: ZH_TW, id: "0404:{531FDEBF-9B4C-4A43-A2AA-960E8FCDC732}{4BDF9F03-C7D3-11D4-B2AB-0080C882687E}" },
    Ime { name: "Microsoft Quick", key: "Ime/Quick", uri: "regionlanguage-quickime", tag: "zh-Hant-TW", langs: ZH_TW, id: "0404:{531FDEBF-9B4C-4A43-A2AA-960E8FCDC732}{6024B45F-5C54-11D4-B921-0080C882687E}" },
    Ime { name: "Microsoft IME (Korean)", key: "Ime/Korean", uri: "regionlanguage-korime", tag: "ko", langs: &["ko"], id: "0412:{A028AE76-01B1-46C2-99C4-ACD9858AE02F}{B5FE1F02-D5F2-4445-9C03-C568F23C99A1}" },
];
fn ime_of(page: u8) -> &'static Ime {
    &IMES[if page >= FUZZY { PINYIN } else { page } as usize]
}

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    match key {
        "Ime/Japanese" | "TimeRegionLanguagePageJapaneseIMEIndexNoLocalDatabase" | "TimeLanguageKeyboardPageJapaneseIMEIndexNoLocalDatabase2" => pg(hwnd, None, read::<JA>, draw, act),
        "Ime/Pinyin" | "TimeRegionLanguagePageCHSPinyinIMENoLocalDatabase" | "TimeLanguageKeyboardPageCHSPinyinIMENoLocalDatabase2" => pg(hwnd, None, read::<PINYIN>, draw, act),
        "Ime/Bopomofo" | "TimeRegionLanguagePageCHTBopomofoIMENoLocalDatabase" | "TimeLanguageKeyboardPageCHTBopomofoIMENoLocalDatabase2" => pg(hwnd, None, read::<BOPOMOFO>, draw, act),
        "Ime/Wubi" => pg(hwnd, None, read::<WUBI>, draw, act),
        "Ime/Changjie" => pg(hwnd, None, read::<CHANGJIE>, draw, act),
        "Ime/Quick" => pg(hwnd, None, read::<QUICK>, draw, act),
        "Ime/Korean" => pg(hwnd, None, read::<KOREAN>, draw, act),
        "Ime/Pinyin/Fuzzy" => pg(hwnd, None, read::<FUZZY>, draw, act),
        "Ime/Pinyin/Lexicon" => pg(hwnd, None, read::<LEXICON>, draw, act),
        _ => None,
    }
}
pub fn title(key: &str) -> Option<String> {
    let known = match key {
        "Ime/Pinyin/Fuzzy" => tr!("Fuzzy pinyin"),
        "Ime/Pinyin/Lexicon" => tr!("Domain lexicons"),
        "TimeRegionLanguagePageJapaneseIMEIndexNoLocalDatabase" | "TimeLanguageKeyboardPageJapaneseIMEIndexNoLocalDatabase2" => IMES[JA as usize].name,
        "TimeRegionLanguagePageCHSPinyinIMENoLocalDatabase" | "TimeLanguageKeyboardPageCHSPinyinIMENoLocalDatabase2" => IMES[PINYIN as usize].name,
        "TimeRegionLanguagePageCHTBopomofoIMENoLocalDatabase" | "TimeLanguageKeyboardPageCHTBopomofoIMENoLocalDatabase2" => IMES[BOPOMOFO as usize].name,
        _ => IMES.iter().find(|i| i.key == key)?.name,
    };
    Some(known.into())
}
/// The page of `ms-settings:<name>`.
pub fn page_of_uri(name: &str) -> Option<&'static str> {
    match name {
        "regionlanguage-chsime-pinyin-domainlexicon" => Some("Ime/Pinyin/Lexicon"),
        "regionlanguage-chsime-pinyin-keyconfig" => Some("Ime/Pinyin"),
        _ => IMES.iter().find(|i| i.uri == name).map(|i| i.key),
    }
}
/// The page of an input method ("0411:{..}{..}").
pub fn page_of_input(id: &str) -> Option<&'static str> {
    IMES.iter().find(|i| i.id.eq_ignore_ascii_case(id)).map(|i| i.key)
}

// ------------------------------------------------------------------ options
const CHS: &str = "Software\\Microsoft\\InputMethod\\Settings\\CHS";
const CHT: &str = "Software\\Microsoft\\InputMethod\\Settings\\CHT";
const IMETC: &str = "Software\\Microsoft\\IME\\15.0\\IMETC";
const IMEKR: &str = "Software\\Microsoft\\IME\\15.0\\IMEKR";
const MSIME: &str = "Software\\Microsoft\\IME\\15.0\\IMEJP\\MSIME";
const MSIME_LOW: &str = "Software\\AppDataLow\\Software\\Microsoft\\IME\\15.0\\IMEJP\\MSIME";
const TOUCH: &str = "Software\\Microsoft\\TabletTip\\1.7";
const CAND_PINYIN: &str = "Software\\Microsoft\\InputMethod\\CandidateWindow\\CHS\\1";
const CAND_WUBI: &str = "Software\\Microsoft\\InputMethod\\CandidateWindow\\CHS\\2";
const TSF3: &str = "Software\\Microsoft\\Input\\TSF\\Tsf3Override";
const POL: &str = "Software\\Policies\\Microsoft\\InputMethod\\Settings\\";

/// Where an option is kept.
#[derive(Clone, Copy)]
enum At {
    Dw(&'static str, &'static str),
    /// A number as text: "0x00000001".
    Sz(&'static str, &'static str),
    /// Windows' privacy settings store: (type, input method, name, where older Windows has it).
    Priv(Ty, &'static str, &'static str, &'static str),
    /// Bits of a DWORD: (key, name, mask, the whole value when it isn't set; None = the
    /// input method has to have made it).
    Bits(&'static str, &'static str, u32, Option<u32>),
    /// One bit of the QWORD of the lexicons.
    Lexicon(u32),
    /// One of these texts, by index.
    Text(&'static str, &'static str, &'static [&'static str]),
    /// Candidates per page; 0 = automatic.
    Count(&'static str),
    /// Font of the candidate window: (key, value, sizes); an index of them.
    FontSize(&'static str, &'static str, [&'static str; 4]),
    /// The same value; an index of FONTS.
    FontName(&'static str, &'static str, [&'static str; 4]),
    /// Previous version of the input method: (class, profile or "", value).
    Older(&'static str, &'static str, &'static str),
    /// Japanese: characters needed before words are suggested, 0 = no suggestions.
    Predict,
}
#[derive(Clone, Copy, PartialEq)]
enum Ty {
    Bool,
    Dword,
    /// "0x00000001"
    Text,
}
enum Kind {
    /// (on, off)
    Flip(u32, u32),
    Pick(Vec<(u32, &'static str)>),
}
/// Runs before the option gets this value: what else has to change with it, or why it can't.
type Also = fn(u32) -> Result<(), &'static str>;
struct Opt {
    section: &'static str,
    name: &'static str,
    desc: &'static str,
    at: At,
    kind: Kind,
    def: u32,
    level: i32,
    /// Policy that takes the choice away: (key, value).
    policy: Option<(String, &'static str)>,
    also: Option<Also>,
}
impl Opt {
    fn desc(mut self, s: &'static str) -> Opt {
        self.desc = s;
        self
    }
    fn section(mut self, s: &'static str) -> Opt {
        self.section = s;
        self
    }
    fn sub(mut self) -> Opt {
        self.level = 1;
        self
    }
    fn policy(mut self, key: &str, value: &'static str) -> Opt {
        self.policy = Some((format!("{POL}{key}"), value));
        self
    }
    fn also(mut self, f: Also) -> Opt {
        self.also = Some(f);
        self
    }
}
fn flip2(name: &'static str, at: At, on: u32, off: u32, def: bool) -> Opt {
    Opt { section: "", name, desc: "", at, kind: Kind::Flip(on, off), def: if def { on } else { off }, level: 0, policy: None, also: None }
}
fn flip(name: &'static str, at: At, def: bool) -> Opt {
    flip2(name, at, 1, 0, def)
}
fn pick(name: &'static str, at: At, def: u32, choices: &[(u32, &'static str)]) -> Opt {
    Opt { section: "", name, desc: "", at, kind: Kind::Pick(choices.to_vec()), def, level: 0, policy: None, also: None }
}

const FONTS: [&str; 6] = ["Microsoft YaHei UI", "DengXian", "SimSun", "SimHei", "KaiTi", "FangSong"];
const SIZES_NEW: [&str; 4] = ["14.00", "16.00", "18.00", "20.00"];
const SIZES_OLD: [&str; 4] = ["11.25", "13.50", "15.00", "18.00"];
const FUZZY_PAIRS: [&str; 10] = ["zh and z", "ch and c", "sh and s", "n and l", "l and r", "f and h", "wang and huang", "ang and an", "eng and en", "ing and in"];
const LEXICONS: [&str; 49] = [
    "Electronic engineering", "Games", "Computer science", "Biochemistry", "Movies", "Automation", "Surveying and mapping", "Ship engineering", "Atmospheric sciences", "Geographic information systems", "Geography", "Geophysics", "Geology",
    "Electric power", "Electrical engineering", "Zoology", "Highway transportation", "Paleontology", "Oceanography", "Sailing", "Chemical engineering", "Chemistry", "Mechanical engineering", "Construction and gardening", "Anatomy", "Entomology",
    "Mechanics", "Forestry", "Coal technology", "Agriculture", "Embryology", "Physiology", "Biophysics", "Oil", "Mathematics", "Fishery sciences", "Astronomy", "Railway technology", "Penology", "Microbiology", "Physics", "Cell biology",
    "Psychology", "Pharmacy", "Metallurgy", "Medical science", "Genetics", "Botany", "Histology",
];
const LEXICON_DEFAULT: u64 = 0x16;
const LETTERS: [(u32, &str); 23] = [
    (65, "A"), (66, "B"), (68, "D"), (69, "E"), (70, "F"), (71, "G"), (72, "H"), (73, "I"), (74, "J"), (75, "K"), (76, "L"), (77, "M"), (78, "N"), (79, "O"), (80, "P"), (81, "Q"), (82, "R"), (83, "S"), (84, "T"), (85, "U"), (87, "W"), (89, "Y"), (90, "Z"),
];
const PAGING: &str = "CustomizedPagingKey";
const NOT_YET: &str = "Appears once the input method has been used";

fn hkcu(key: &str, name: &str) -> Option<u32> {
    reg_get_dword(HKEY_CURRENT_USER, key, name)
}
/// Shift and Ctrl in the low bits (0 Shift, 1 Ctrl, 2 neither, 3 both), 0x10 = Ctrl+Space is off.
fn no_switch_key(v: u32) -> bool {
    v & 3 == 2 && v & 0x10 != 0
}
fn switch_keys(value: &'static str, shift: Also, space: Also) -> [Opt; 2] {
    [
        pick(tr!("Chinese/English mode switch"), At::Bits(CHS, value, 3, Some(0)), 0, &[(0, tr!("Shift")), (1, tr!("Ctrl")), (3, tr!("Shift or Ctrl")), (2, tr!("Neither"))]).section(tr!("Keys")).also(shift),
        flip2(tr!("Ctrl + Space switches the mode too"), At::Bits(CHS, value, 0x10, Some(0)), 0, 1, true).sub().also(space),
    ]
}
fn keep_switch(value: &str, mask: u32, v: u32) -> Result<(), &'static str> {
    let new = put_bits(hkcu(CHS, value).unwrap_or(0), mask, v);
    if no_switch_key(new) { Err(tr!("Leave at least one key that switches between Chinese and English.")) } else { Ok(()) }
}
fn letter_free(v: u32, other: &str, other_on: &str, def: u32) -> Result<(), &'static str> {
    let taken = hkcu(CHS, other_on) != Some(0) && hkcu(CHS, other).unwrap_or(def) == v;
    if taken { Err(tr!("The other shortcut uses this letter.")) } else { Ok(()) }
}
/// "Character input based on a phrase" and the page keys can't use the same pair of keys.
fn phrase_pair(phrase: u32) -> u32 {
    match phrase {
        1 => 0xF00,
        2 => 0xF,
        _ => 0,
    }
}
fn paging_freed(pair: u32, v: u32) -> Result<(), &'static str> {
    if v == 0 && phrase_pair(hkcu(CHS, "Character input based on a phrase").unwrap_or(0)) == pair {
        put(&At::Dw(CHS, "Character input based on a phrase"), 0);
    }
    Ok(())
}

fn options(page: u8) -> Vec<Opt> {
    match page {
        JA => japanese(),
        PINYIN => pinyin(),
        WUBI => wubi(),
        BOPOMOFO => bopomofo(),
        CHANGJIE => table_ime(["Enable CJK Unified Ideographs Extensions Changjie", "Include HKSCS Characters Changjie", "Enable Beep Feedback Changjie", "Enable Switch Character Width Hotkey Changjie", "Enable Associated Phrase Changjie", "Default Input Mode Changjie", "CandidateWindowFontSizeChangjie", "Mode Change Key Changjie"], false, IMES[4].id),
        QUICK => table_ime(["Enable CJK Unified Ideographs Extensions Quick", "Include HKSCS Characters Quick", "Enable Beep Feedback Quick", "Enable Switch Character Width Hotkey Quick", "Enable Associated Phrase Quick", "Default Input Mode Quick", "CandidateWindowFontSizeQuick", "Mode Change Key Quick"], true, IMES[5].id),
        KOREAN => vec![
            pick(tr!("Hardware keyboard layout"), At::Dw(IMEKR, "InputMethod"), 0, &[(0, "2 Beolsik"), (1, "3 Beolsik 390"), (2, tr!("3 Beolsik Final"))]).section(tr!("General")),
            flip(tr!("Extended Hanja"), At::Dw(IMEKR, "KSC5657"), true).desc(tr!("Offer more Hanja characters when converting")).policy("KOR", "EnableExtendedHanja"),
            older(IMES[6].id, "NoTsf3Override5", false).policy("KOR", "ConfigureKoreanIMEVersion"),
        ],
        FUZZY => {
            let mut v = vec![
                flip(tr!("Smart fuzzy pinyin"), At::Dw(CHS, "EnableSmartFuzzyPinyin"), true).desc(tr!("Finds the pairs you mix up by itself")),
                flip(tr!("Fuzzy pinyin"), At::Dw(CHS, "Enable Fuzzy Input"), false).desc(tr!("Treat these sounds as the same")),
            ];
            v.extend(FUZZY_PAIRS.iter().enumerate().map(|(i, n)| flip(n, At::Bits(CHS, "Fuzzy Pair Setting", 1 << i, Some(0x380)), 0x380 >> i & 1 != 0).sub()));
            v
        }
        _ => {
            let mut v = vec![
                flip(tr!("Use domain lexicons"), At::Dw(CHS, "EnableDomainType"), true).desc(tr!("Words of these areas are suggested first")),
                flip(tr!("Use extra domain lexicons"), At::Dw(CHS, "EnableExtraDomainType"), false),
            ];
            v.extend(LEXICONS.iter().enumerate().map(|(i, n)| flip(n, At::Lexicon(i as u32), LEXICON_DEFAULT >> i & 1 != 0).sub()));
            v
        }
    }
}
/// `by_profile`: the input methods that share a class.
fn older(id: &'static str, value: &'static str, by_profile: bool) -> Opt {
    let at = At::Older(&id[5..43], if by_profile { &id[43..] } else { "" }, value);
    flip(tr!("Use the previous version of this input method"), at, false).section(tr!("Compatibility")).desc(tr!("If something doesn't work with the new one. Programs that are open may need to be started again"))
}
fn candidates(key: &'static str, id: &'static str, menu_on: u32, menu_desc: &'static str) -> Vec<Opt> {
    let old = get(&At::Older(&id[5..43], "", "NoTsf3Override2"), 0) == Some(1);
    let (value, sizes, def) = if old { ("FontStyle", SIZES_OLD, 1) } else { ("FontStyleTSF3", SIZES_NEW, 0) };
    let fonts: Vec<(u32, &'static str)> = FONTS.iter().enumerate().map(|(i, f)| (i as u32, *f)).collect();
    vec![
        pick(tr!("Candidates per page"), At::Count(key), 0, &[(0, tr!("Automatic")), (3, "3"), (4, "4"), (5, "5"), (6, "6"), (7, "7"), (8, "8"), (9, "9")]).section(tr!("Candidate window")),
        pick(tr!("Font size"), At::FontSize(key, value, sizes), def, &[(0, tr!("Small")), (1, tr!("Medium")), (2, tr!("Large")), (3, tr!("Extra large"))]),
        pick(tr!("Font"), At::FontName(key, value, sizes), 0, &fonts),
        flip(tr!("Show the emoticon and symbol panel button"), At::Dw(key, "ShowSymbolViewActionButton"), true),
        flip2(tr!("Show the menu of a candidate"), At::Dw(key, "ContextMenuFlags"), menu_on, 0, true).desc(menu_desc),
    ]
}
fn chinese_look() -> [Opt; 3] {
    [
        pick(tr!("Input mode at the start"), At::Dw(CHS, "Default Mode"), 0, &[(0, tr!("Chinese")), (1, tr!("English"))]).desc(tr!("Pinyin and Wubi share this one")),
        pick(tr!("Mode icon beside the text cursor"), At::Dw(CHS, "Floating Icon Time Key"), 0, &[(0, tr!("Never")), (1000, "For 1 second"), (3000, "For 3 seconds")]),
        flip(tr!("Use the IME toolbar"), At::Dw(CHS, "ToolBarEnabled"), false),
    ]
}
fn pinyin() -> Vec<Opt> {
    let p = |n, name, def| flip(n, At::Priv(Ty::Bool, "Pinyin", name, CHS), def);
    let d = |n, name, def| flip(n, At::Dw(CHS, name), def);
    let mut v = vec![
        pick(tr!("Pinyin style"), At::Dw(CHS, "Enable Double Pinyin"), 0, &[(0, tr!("Full pinyin")), (1, tr!("Double pinyin"))]).section(tr!("General")),
        pick(tr!("Double pinyin scheme"), At::Dw(CHS, "DoublePinyinScheme"), 0, &[(0, "Microsoft"), (1, tr!("Intelligent ABC")), (2, "Sogou"), (3, tr!("Natural code"))]).sub(),
        d(tr!("Expand double pinyin to full pinyin"), "Expand Double Pinyin", true).sub(),
        d(tr!("Super abbreviated pinyin"), "EnableSuperAbbreviatedPinyin", true).desc(tr!("Type only the first letters of a phrase")),
        d(tr!("Correct typing mistakes"), "Enable Auto Correction", true),
        pick(tr!("Character set"), At::Dw(CHS, "Output CharSet"), 0, &[(0, tr!("Simplified Chinese")), (1, tr!("Traditional Chinese"))]),
        d(tr!("Start in half-width mode"), "HalfWidthInputModeByDefault", true),
        d(tr!("Use English punctuation in Chinese mode"), "UseEnglishPunctuationsInChineseInputMode", false),
        d(tr!("Adjust punctuation between digits"), "Enable Pinyin Intelligent Punctuation Adjustment", true).desc(tr!("Commas, periods and colons in a number")),
        d(tr!("Number pad types numbers"), "Enable NumPad Input", true).desc(tr!("Instead of choosing a candidate")),
    ];
    v.extend(chinese_look());
    v.extend(switch_keys("English Switch Key", |v| keep_switch("English Switch Key", 3, v), |v| keep_switch("English Switch Key", 0x10, v)));
    v.extend([
        d(tr!("Shift + Space switches full and half width"), "EnableFullHalfWidthSwitchKey", false),
        d(tr!("Ctrl + . switches Chinese and English punctuation"), "EnableChineseEnglishPunctuationSwitch", true),
        d(tr!("Ctrl + Shift + a letter switches Simplified and Traditional"), "EnableSimplifiedTraditionalOutputSwitch", true).also(|v| if v == 0 { Ok(()) } else { letter_free(hkcu(CHS, "SimplifiedTraditionalOutputSwitchKey").unwrap_or(70), "OpenEmoticonSymbolViewKey", "EnableOpenEmoticonSymbolView", 66) }),
        pick(tr!("Letter"), At::Dw(CHS, "SimplifiedTraditionalOutputSwitchKey"), 70, &LETTERS).sub().also(|v| letter_free(v, "OpenEmoticonSymbolViewKey", "EnableOpenEmoticonSymbolView", 66)),
        d(tr!("Ctrl + Shift + a letter opens emoticons and symbols"), "EnableOpenEmoticonSymbolView", true).also(|v| if v == 0 { Ok(()) } else { letter_free(hkcu(CHS, "OpenEmoticonSymbolViewKey").unwrap_or(66), "SimplifiedTraditionalOutputSwitchKey", "EnableSimplifiedTraditionalOutputSwitch", 70) }),
        pick(tr!("Letter"), At::Dw(CHS, "OpenEmoticonSymbolViewKey"), 66, &LETTERS).sub().also(|v| letter_free(v, "SimplifiedTraditionalOutputSwitchKey", "EnableSimplifiedTraditionalOutputSwitch", 70)),
        flip2("- and = turn the page of candidates", At::Bits(CAND_PINYIN, PAGING, 0xF00, Some(0)), 0, 0xF, true).desc(tr!("Page Up and Page Down always do")).also(|v| paging_freed(0xF00, v)),
        flip2(tr!("[ and ] turn the page of candidates"), At::Bits(CAND_PINYIN, PAGING, 0xF, Some(0)), 0, 0xF, true).also(|v| paging_freed(0xF, v)),
        flip2(tr!(", and . turn the page of candidates"), At::Bits(CAND_PINYIN, PAGING, 0xF0, Some(0)), 0, 0xF, true),
        pick(tr!("Take one character of a phrase"), At::Dw(CHS, "Character input based on a phrase"), 0, &[(0, tr!("Off")), (1, "With - and ="), (2, "With [ and ]")]).desc(tr!("These keys then don't turn the page")).also(|v| {
            let pair = phrase_pair(v);
            if pair != 0 {
                put(&At::Bits(CAND_PINYIN, PAGING, pair, Some(0)), 0xF);
            }
            Ok(())
        }),
        p(tr!("Learn from what I type"), "Enable self-learning", true).section(tr!("Words and learning")).desc(tr!("Kept on this PC")),
        p(tr!("Smart self-learning"), "EnableSmartSelfLearning", true).sub(),
        p(tr!("Order candidates by how I use them"), "Enable Dynamic Candidate Ranking", true),
        p(tr!("Use my own phrases"), "Enable EUDP", true),
        p(tr!("Get candidates from the cloud"), "Enable Cloud Candidate", false).desc(tr!("Sends what you type to Microsoft")).policy("Shared", "Enable Cloud Candidate"),
        p(tr!("Show stickers"), "EnableLiveSticker", false).policy("CHS", "EnableLiveSticker"),
        d(tr!("Suggest hot and popular words"), "Enable Hot And Popular Word Search", true),
        d(tr!("Tell me about hot words"), "EnableHap", true).sub(),
        d(tr!("Names of people"), "EnablePeopleName", true).desc(tr!("A mode for typing names")),
        d(tr!("Tell me about it when I type a name"), "EnablePeopleNameTip", true).sub(),
        d("U mode", "EnableUMode", true).desc(tr!("Type u, then the strokes or the parts of a character")),
        d("V mode", "EnableVMode", true).desc(tr!("Type v for numbers, dates and sums")),
    ]);
    v.extend(candidates(CAND_PINYIN, IMES[1].id, 0x17, ""));
    v.push(older(IMES[1].id, "NoTsf3Override2", false).policy("CHS", "ConfigureSimplifiedChineseIMEVersion"));
    v
}
fn wubi() -> Vec<Opt> {
    let d = |n, name, def| flip(n, At::Dw(CHS, name), def);
    let enter = [(0, tr!("Clears the code")), (1, tr!("Types the code"))];
    let mut v = vec![
        pick(tr!("Input mode"), At::Dw(CHS, "PinyinMixEnable"), 1, &[(1, tr!("Wubi and Pinyin mixed")), (0, "Wubi")]).section(tr!("General")),
        d(tr!("Only single characters"), "Wubi Single Char Candidate", false).desc(tr!("No phrases among the candidates")),
        d(tr!("Beep when a code of 4 letters is wrong"), "Wubi Beep Enable", true),
        d(tr!("Adjust punctuation between digits"), "Enable Wubi Intelligent Punctuation Adjustment", true).desc(tr!("Commas, periods and colons in a number")),
        d(tr!("Use my own phrases"), "Enable Wubi EUDP", true),
    ];
    v.extend(chinese_look());
    v.extend([
        d(tr!("Show the rest of the code"), "Wubi Candidate Encoding", true).section(tr!("Wubi mode")),
        d(tr!("Type the only candidate of a code of 4 letters at once"), "Wubi Auto-finalize Enable", true),
        pick(tr!("Enter key"), At::Dw(CHS, "WubiEnterKeyAction"), 0, &enter),
        d(tr!("Show the rest of the code"), "WubiCandidateEncodingForMix", true).section(tr!("Mixed mode")),
        d(tr!("Show the Wubi code of Pinyin candidates"), "WubiCodingForPinyinCandEnabled", true),
        d(tr!("Type the only candidate of a code of 4 letters at once"), "WubiAutoFinalizeForMixEnable", true),
        d(tr!("Type the first candidate at the fifth letter"), "WubiAutoFinalizeAt5thKeyEnable", false),
        pick(tr!("Enter key"), At::Dw(CHS, "WubiEnterKeyActionForMix"), 0, &enter),
    ]);
    v.extend(switch_keys("Wubi English Switch Key", |v| keep_switch("Wubi English Switch Key", 3, v), |v| keep_switch("Wubi English Switch Key", 0x10, v)));
    v.extend(candidates(CAND_WUBI, IMES[2].id, 0x10, ""));
    v.push(older(IMES[2].id, "NoTsf3Override2", false).policy("CHS", "ConfigureSimplifiedChineseIMEVersion"));
    v
}
/// The Pinyin layouts of Bopomofo.
fn pinyin_layout(v: u32) -> bool {
    v == 0x100022 || v == 0x100024
}
const BOPO_LAYOUT: &str = "Keyboard Layout Setting.New Phonetic";
const BOPO_AUTO: &str = "Enable Intelligent Auto Input Switch";
fn bopomofo() -> Vec<Opt> {
    let s = |n, name, def| flip(n, At::Sz(IMETC, name), def);
    let p = |n, name, def| flip(n, At::Priv(Ty::Text, "Bopomofo", name, IMETC), def);
    let mut v = vec![
        pick(tr!("Input mode at the start"), At::Sz(IMETC, "Default Input Mode"), 0, &[(0, tr!("Chinese")), (1, tr!("English"))]).section(tr!("General")),
        pick(tr!("Keyboard layout"), At::Sz(IMETC, BOPO_LAYOUT), 0x20010, &[(0x20010, tr!("Standard")), (0x20011, "Eten"), (0x100022, tr!("Hanyu Pinyin")), (0x100024, tr!("Taiwan Pinyin"))]).also(|v| {
            if pinyin_layout(v) {
                put(&At::Sz(IMETC, BOPO_AUTO), 0);
            }
            Ok(())
        }),
        flip(tr!("Type Simplified Chinese"), At::Sz(IMETC, "Enable Simplified Chinese Output"), false),
        s(tr!("Accept the sounds of a syllable in any order"), "Allow CNS Input Sequence", false),
        s(tr!("Finish the text when punctuation is typed"), "Enable Punctuation Auto Finalize", false),
        s(tr!("Suggest associated phrases"), "Prompt Associate Phrase.Intelligent", false),
        s(tr!("Beep when something is wrong"), "Enable Warning Beep Feedback", true),
        flip(tr!("Use the IME toolbar"), At::Dw(CHT, "ToolBarEnabled"), false).desc(tr!("Bopomofo, Changjie and Quick share this one")),
    ];
    if !pinyin_layout(get(&At::Sz(IMETC, BOPO_LAYOUT), 0x20010).unwrap_or(0)) {
        v.push(s(tr!("Switch between Chinese and English by itself"), BOPO_AUTO, false));
        v.push(s(tr!("Fuzzy sounds"), "Enable Fuzzy Input", false).desc(tr!("Treat similar sounds as the same. The pairs are in the advanced settings")));
    }
    v.extend([
        pick(tr!("Left Shift"), At::Sz(IMETC, "Left Shift Usage"), 0, &[(0, tr!("Switches Chinese and English")), (2, tr!("Nothing"))]).section(tr!("Keys")),
        pick(tr!("Right Shift"), At::Sz(IMETC, "Right Shift Usage"), 1, &[(1, tr!("Switches Chinese and English")), (2, tr!("Nothing"))]),
        s(tr!("Shift + Space switches full and half width"), "Enable Switch Character Width Hotkey", true),
        p(tr!("Learn new phrases"), "Enable New Phrase Learning", true).section(tr!("Words and learning")).desc(tr!("Kept on this PC")),
        p(tr!("Learn from my corrections"), "Enable Personal Regulating", true),
        p(tr!("Use my own phrases"), "Enable User Defined Phrases", true),
        p(tr!("Keep the order of the candidates"), "Fixed Candidate Order.New Phonetic", false),
        pick(tr!("Text size"), At::Sz(IMETC, "UI Font Setting"), 0, &[(0, tr!("Normal")), (1, tr!("Large")), (2, tr!("Extra large"))]).section(tr!("Candidate window")).also(|v| {
            put(&At::Dw(CHT, "UI Font Setting"), v);
            Ok(())
        }),
        s(tr!("Only Big5 characters"), "Output Big5 Only", false).section(tr!("Characters")),
        s(tr!("Unicode Extension A"), "Include Extension A Characters", false),
        s(tr!("Unicode Extension B"), "Include Extension B Characters", false),
        s(tr!("Hong Kong characters (HKSCS)"), "Include HKSCS Characters", false),
        older(IMES[3].id, "NoTsf3Override4", false).policy("CHT", "ConfigureTraditionalChineseIMEVersion"),
    ]);
    v
}
/// Changjie and Quick. `n`: their names of the values.
fn table_ime(n: [&'static str; 8], hkscs: bool, id: &'static str) -> Vec<Opt> {
    vec![
        pick(tr!("Input mode at the start"), At::Dw(CHT, n[5]), 0, &[(0, tr!("English")), (1, tr!("Chinese"))]).section(tr!("General")),
        flip(tr!("Suggest associated phrases"), At::Dw(CHT, n[4]), true),
        flip(tr!("Beep when something is wrong"), At::Dw(CHT, n[2]), true),
        flip(tr!("Use the IME toolbar"), At::Dw(CHT, "ToolBarEnabled"), false).desc(tr!("Bopomofo, Changjie and Quick share this one")),
        pick(tr!("Chinese/English mode switch"), At::Dw(CHT, n[7]), 0, &[(0, tr!("Either Shift")), (1, tr!("Left Shift")), (2, tr!("Right Shift")), (3, tr!("Off"))]).section(tr!("Keys")),
        flip(tr!("Shift + Space switches full and half width"), At::Dw(CHT, n[3]), true),
        pick(tr!("Text size"), At::Dw(CHT, n[6]), 0, &[(0, tr!("Normal")), (1, tr!("Large")), (2, tr!("Extra large"))]).section(tr!("Candidate window")),
        pick(tr!("Unicode extensions"), At::Dw(CHT, n[0]), 0, &[(0, tr!("None")), (1, tr!("Extension A")), (2, tr!("Extensions A and B"))]).section(tr!("Characters")),
        flip(tr!("Hong Kong characters (HKSCS)"), At::Dw(CHT, n[1]), hkscs),
        older(id, "NoTsf3Override2", true).policy("CHT", "ConfigureTraditionalChineseIMEVersion"),
    ]
}
fn japanese() -> Vec<Opt> {
    let atok = reg_get_string(HKEY_CURRENT_USER, MSIME, "keystyle").as_deref() == Some("ATOK");
    let key = |name, plain, with_atok, def, choices: &[(u32, &'static str)]| pick(name, At::Dw(MSIME, if atok { with_atok } else { plain }), def, choices).sub();
    let (on, off, both) = ((0, tr!("Turns the IME on")), (1, tr!("Turns the IME off")), (2, tr!("Turns the IME on or off")));
    let keys_on = At::Dw(MSIME, if atok { "IsKeyAssignmentEnabled_ATOK" } else { "IsKeyAssignmentEnabled" });
    let mut v = vec![
        flip2(tr!("Kana input"), At::Dw(MSIME_LOW, "kanaMd"), 1, 2, false).section(tr!("General")).desc(tr!("Type with the kana on the keys instead of romaji")).also(|v| {
            if v == 1 {
                put(&At::Dw(TOUCH, "EnableCompatibilityKeyboard"), 1);
            }
            Ok(())
        }),
        flip(tr!("Alt + Katakana/Hiragana/Romaji switches kana and romaji"), At::Dw(MSIME, "IsKanaInputToggleKeyEnabled"), false).sub(),
        pick(tr!("Punctuation"), At::Bits(MSIME, "option1", 0x30000, None), 1, &[(1, "\u{3001}\u{3002}"), (0, "\u{FF0C}\u{FF0E}"), (2, "\u{3001}\u{FF0E}"), (3, "\u{FF0C}\u{3002}")]),
        pick(tr!("Space"), At::Dw(MSIME, "InputSpace"), 0, &[(0, tr!("As wide as the input mode")), (1, tr!("Always full width")), (2, tr!("Always half width"))]),
        pick(tr!("Number pad"), At::Bits(MSIME, "Option3", 0x600, None), 0, &[(2, tr!("As wide as the input mode")), (1, tr!("Always full width")), (0, tr!("Always half width"))]),
        flip(tr!("Use the IME toolbar"), At::Dw(MSIME_LOW, "ToolBarEnabled"), false),
        flip(tr!("Hiragana"), At::Bits(MSIME, "NonKanjiCandidate", 1, None), true).section(tr!("Also offer as candidates")),
        flip(tr!("Full-width katakana"), At::Bits(MSIME, "NonKanjiCandidate", 2, None), true),
        flip(tr!("Half-width katakana"), At::Bits(MSIME, "NonKanjiCandidate", 4, None), false),
        flip(tr!("Romaji"), At::Bits(MSIME, "NonKanjiCandidate", 8, None), false),
        pick(tr!("Key style"), At::Text(MSIME, "keystyle", &["NATURAL", "ATOK"]), 0, &[(0, tr!("Microsoft IME")), (1, "ATOK")]).section(tr!("Keys")),
        flip(tr!("Choose what these keys do"), keys_on, false),
    ];
    if get(&keys_on, 0) == Some(1) {
        let muhenkan = if atok { tr!("Hiragana or IME off") } else { tr!("Hiragana or katakana") };
        let henkan: &[_] = if atok { &[on, off, both] } else { &[on, off, both, (3, tr!("Converts again"))] };
        v.extend([
            key(tr!("Muhenkan"), "KeyAssignmentMuhenkan", "KeyAssignmentMuhenkan_ATOK", 3, &[on, off, both, (3, muhenkan)]),
            key(tr!("Henkan"), "KeyAssignmentHenkan", "KeyAssignmentHenkan_ATOK", if atok { 2 } else { 3 }, henkan),
            key("Ctrl + Space", "KeyAssignmentCtrlSpace", "KeyAssignmentCtrlSpace_ATOK", 4, &[both, (4, tr!("Nothing"))]),
            key("Shift + Space", "KeyAssignmentShiftSpace", "KeyAssignmentShiftSpace_ATOK", 3, &[(3, tr!("Space of the other width")), both, (4, tr!("Nothing"))]),
        ]);
    }
    v.extend([
        pick(tr!("Suggest words after"), At::Predict, 1, &[(0, tr!("Off")), (1, "1 character"), (2, "2 characters"), (3, "3 characters"), (4, "4 characters"), (5, "5 characters")]).section(tr!("Suggestions and learning")),
        flip(tr!("From my input history"), At::Priv(Ty::Bool, "Japanese", "PredictionUseInputHistory", MSIME), true).sub(),
        flip(tr!("From the system dictionary"), At::Dw(MSIME, "PredictionUseSystemDictionary"), true).sub(),
        flip(tr!("From the cloud"), At::Priv(Ty::Bool, "Japanese", "UseCloudSuggestion", MSIME), false).sub().desc(tr!("Sends what you type to Microsoft")).policy("Shared", "Enable Cloud Candidate").also(|v| {
            if v != 0 {
                put(&At::Dw(MSIME, "OnDemandCloudSuggestion"), 0);
                put(&At::Dw(MSIME, "CloudSuggestion"), 1);
            }
            Ok(())
        }),
        flip2(tr!("Learn from what I type"), At::Priv(Ty::Dword, "Japanese", "LearningLevel", MSIME), 0x3C, 0x8000_0000, true).desc(tr!("Kept on this PC")).also(|_| {
            const DICTS: &str = "Software\\Microsoft\\IME\\15.0\\IMEJP\\Dictionaries";
            put(&At::Dw(DICTS, "DictTimeStamp"), hkcu(DICTS, "DictTimeStamp").unwrap_or(0).wrapping_add(1));
            Ok(())
        }),
        pick(tr!("Japanese touch keyboard"), At::Dw(TOUCH, "Enable12KeyLayout"), 0, &[(0, "QWERTY"), (1, "12 keys")]).section(tr!("Touch keyboard")),
        pick(tr!("Typing on the 12 keys"), At::Dw(TOUCH, "EnableMultiTap"), 1, &[(1, tr!("Flick and repeated taps")), (0, tr!("Flick only"))]),
        older(IMES[0].id, "NoTsf3Override2", false).policy("JPN", "ConfigureJapaneseIMEVersion"),
    ]);
    v
}

// ------------------------------------------------------------------ values
/// `v`, shifted to the lowest bit of `mask`, in place of those bits of `old`.
fn put_bits(old: u32, mask: u32, v: u32) -> u32 {
    old & !mask | v << mask.trailing_zeros() & mask
}
fn get_bits(all: u32, mask: u32) -> u32 {
    (all & mask) >> mask.trailing_zeros()
}
/// "0x00020010"
fn number(s: &str) -> Option<u32> {
    let s = s.trim();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}
/// "14.00pt;Regular;;SimSun": the size and the name.
fn font_parts(s: &str) -> Option<(&str, &str)> {
    let mut f = s.split(';');
    let size = f.next()?.strip_suffix("pt")?;
    Some((size, f.nth(2).filter(|n| !n.is_empty())?))
}
fn font_text(size: &str, name: &str) -> String {
    format!("{size}pt;Regular;;{name}")
}
/// Index of a size: "14.00" and "14" are the same.
fn size_index(sizes: &[&str; 4], s: &str) -> Option<usize> {
    let n: f32 = s.parse().ok()?;
    sizes.iter().position(|x| x.parse::<f32>().is_ok_and(|x| (x - n).abs() < 0.01))
}
fn older_key(class: &str, profile: &str) -> String {
    if profile.is_empty() { format!("{TSF3}\\{class}") } else { format!("{TSF3}\\{class}\\{profile}") }
}

/// The value of an option; None when it can't be known or set.
fn get(at: &At, def: u32) -> Option<u32> {
    let text = |k: &str, n: &str| reg_get_string(HKEY_CURRENT_USER, k, n);
    Some(match *at {
        At::Dw(k, n) => hkcu(k, n).unwrap_or(def),
        At::Sz(k, n) => text(k, n).and_then(|s| number(&s)).unwrap_or(def),
        At::Priv(ty, ime, n, legacy) => store_get(ty, ime, n).or_else(|| if ty == Ty::Text { text(legacy, n).and_then(|s| number(&s)) } else { hkcu(legacy, n) }).unwrap_or(def),
        At::Bits(k, n, mask, whole) => get_bits(hkcu(k, n).or(whole)?, mask),
        At::Lexicon(bit) => (lexicons() >> bit & 1) as u32,
        At::Text(k, n, all) => match text(k, n) {
            Some(s) => all.iter().position(|x| *x == s).map_or(u32::MAX, |i| i as u32),
            None => def,
        },
        At::Count(k) => if hkcu(k, "EnableFixedCandidateCountMode").unwrap_or(0) != 0 { hkcu(k, "MaxCandidates").unwrap_or(7) } else { 0 },
        At::FontSize(k, n, sizes) => match text(k, n) {
            Some(s) => font_parts(&s).and_then(|f| size_index(&sizes, f.0)).map_or(u32::MAX, |i| i as u32),
            None => def,
        },
        At::FontName(k, n, _) => match text(k, n) {
            Some(s) => font_parts(&s).and_then(|f| FONTS.iter().position(|x| x.eq_ignore_ascii_case(f.1))).map_or(u32::MAX, |i| i as u32),
            None => def,
        },
        At::Older(class, profile, n) => hkcu(&older_key(class, profile), n).unwrap_or(0),
        At::Predict => {
            let any = get(&HISTORY, 1) != Some(0) || hkcu(MSIME, "PredictionUseSystemDictionary") != Some(0);
            if any { store_get(Ty::Dword, "Japanese", PREDICT_LEN).or_else(|| hkcu(MSIME, PREDICT_LEN)).unwrap_or(1).clamp(1, 5) } else { 0 }
        }
    })
}
const HISTORY: At = At::Priv(Ty::Bool, "Japanese", "PredictionUseInputHistory", MSIME);
const PREDICT_LEN: &str = "PredictionMinimumCompositionStringLength";
fn lexicons() -> u64 {
    reg_get_binary(HKEY_CURRENT_USER, CHS, "DomainType").and_then(|b| b.try_into().ok()).map_or(LEXICON_DEFAULT, u64::from_le_bytes)
}
fn put(at: &At, v: u32) -> bool {
    let dw = |k: &str, n: &str, v: u32| {
        make_key(k);
        set_dword(HKEY_CURRENT_USER, k, n, v)
    };
    let sz = |k: &str, n: &str, s: &str| {
        make_key(k);
        reg_set_string(HKEY_CURRENT_USER, k, n, s)
    };
    match *at {
        At::Dw(k, n) => dw(k, n, v),
        At::Sz(k, n) => sz(k, n, &format!("0x{v:08x}")),
        At::Priv(ty, ime, n, legacy) => store_put(ty, ime, n, v) || if ty == Ty::Text { sz(legacy, n, &format!("0x{v:08x}")) } else { dw(legacy, n, v) },
        At::Bits(k, n, mask, whole) => hkcu(k, n).or(whole).is_some_and(|old| dw(k, n, put_bits(old, mask, v))),
        At::Lexicon(bit) => {
            make_key(CHS);
            let all = lexicons() & !(1 << bit) | (v as u64 & 1) << bit;
            reg_set(HKEY_CURRENT_USER, CHS, "DomainType", 11 /*REG_QWORD*/, &all.to_le_bytes())
        }
        At::Text(k, n, all) => all.get(v as usize).is_some_and(|s| sz(k, n, s)),
        At::Count(k) => dw(k, "EnableFixedCandidateCountMode", (v != 0) as u32) && dw(k, "MaxCandidates", if v == 0 { 7 } else { v }),
        At::FontSize(k, n, sizes) => {
            let old = reg_get_string(HKEY_CURRENT_USER, k, n).unwrap_or_default();
            let name = font_parts(&old).map_or(FONTS[0], |f| f.1);
            sizes.get(v as usize).is_some_and(|s| sz(k, n, &font_text(s, name)))
        }
        At::FontName(k, n, sizes) => {
            let old = reg_get_string(HKEY_CURRENT_USER, k, n).unwrap_or_default();
            let size = font_parts(&old).map_or(sizes[(n == "FontStyle") as usize], |f| f.0);
            FONTS.get(v as usize).is_some_and(|f| sz(k, n, &font_text(size, f)))
        }
        At::Older(class, profile, n) => {
            // the text services notice a change of this value
            set_dword(HKEY_CURRENT_USER, &older_key(class, profile), n, v) && set_dword(HKEY_CURRENT_USER, TSF3, "DummyValue", (hkcu(TSF3, "DummyValue").unwrap_or(0) == 0) as u32)
        }
        At::Predict => {
            let dict = At::Dw(MSIME, "PredictionUseSystemDictionary");
            if v == 0 {
                return put(&dict, 0) && put(&HISTORY, 0);
            }
            if get(&At::Predict, 1) == Some(0) {
                put(&dict, 1);
                put(&HISTORY, 1);
            }
            store_put(Ty::Dword, "Japanese", PREDICT_LEN, v) || dw(MSIME, PREDICT_LEN, v)
        }
    }
}

// Windows' store of privacy settings, which has some options since Windows 11. Signatures from Windows' own calls.
/// Four texts of an entry's address, and a field that is always empty here.
#[repr(C)]
struct StoreKey([*const u16; 5]);
const STORE: &str = "CorePrivacySettingsStore.dll";
fn store_key<R>(ime: &str, name: &str, f: impl FnOnce(&StoreKey) -> R) -> R {
    let (a, b, c, d) = (wz("IME"), wz(ime), wz(name), wz(""));
    f(&StoreKey([a.as_ptr(), b.as_ptr(), c.as_ptr(), d.as_ptr(), null()]))
}
fn store_get(ty: Ty, ime: &str, name: &str) -> Option<u32> {
    type Num = unsafe extern "system" fn(i32, *const c_void, *const StoreKey, *mut u32, *mut u32) -> HRESULT;
    type Text = unsafe extern "system" fn(i32, *const c_void, *const StoreKey, *mut *mut u16, *mut u32) -> HRESULT;
    let mut more = 0u32;
    store_key(ime, name, |k| unsafe {
        if ty == Ty::Text {
            let get: Text = std::mem::transmute(dynproc(STORE, b"CPSSGetStringSettingByKey\0")?);
            let free: unsafe extern "system" fn(*mut u16) -> HRESULT = std::mem::transmute(dynproc(STORE, b"CPSSFreeStringSetting\0")?);
            let mut s = null_mut();
            if get(1, null(), k, &mut s, &mut more) < 0 || s.is_null() {
                return None;
            }
            let v = number(&from_ptr(s));
            free(s);
            return v;
        }
        let get: Num = std::mem::transmute(dynproc(STORE, if ty == Ty::Bool { b"CPSSGetBoolSettingByKey\0" as &[u8] } else { b"CPSSGetDwordSettingByKey\0" })?);
        let mut v = 0u32;
        (get(1, null(), k, &mut v, &mut more) >= 0).then_some(v)
    })
}
fn store_put(ty: Ty, ime: &str, name: &str, v: u32) -> bool {
    type Num = unsafe extern "system" fn(i32, *const c_void, *const StoreKey, u32, *const u16) -> HRESULT;
    type Text = unsafe extern "system" fn(i32, *const c_void, *const StoreKey, *const u16, *const u16) -> HRESULT;
    let who = wz("RustyExplorer");
    store_key(ime, name, |k| unsafe {
        let f = match ty {
            Ty::Bool => dynproc(STORE, b"CPSSPutBoolSettingByKey\0"),
            Ty::Dword => dynproc(STORE, b"CPSSPutDwordSettingByKey\0"),
            Ty::Text => dynproc(STORE, b"CPSSPutStringSettingByKey\0"),
        };
        let Some(f) = f else { return false };
        if ty == Ty::Text {
            std::mem::transmute::<*const c_void, Text>(f)(1, null(), k, wz(&format!("0x{v:08x}")).as_ptr(), who.as_ptr()) >= 0
        } else {
            std::mem::transmute::<*const c_void, Num>(f)(1, null(), k, v, who.as_ptr()) >= 0
        }
    })
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetKeySecurity(k: HKEY, what: u32, sd: *mut c_void, n: *mut u32) -> u32;
    fn RegSetKeySecurity(k: HKEY, what: u32, sd: *const c_void) -> u32;
    fn ConvertSecurityDescriptorToStringSecurityDescriptorW(sd: *const c_void, rev: u32, what: u32, s: *mut *mut u16, n: *mut u32) -> BOOL;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(s: *const u16, rev: u32, sd: *mut *mut c_void, n: *mut u32) -> BOOL;
}
/// Store apps and the text input host may read these keys: Windows gives them the same when it makes one.
fn with_readers(sddl: &str) -> Option<String> {
    const HOST: &str = "S-1-15-3-1024-1502825166-1963708345-2616377461-2562897074-4192028372-3968301570-1997628692-1435953622";
    let at = sddl.find('(')?;
    let ace: String = ["AC", HOST].iter().map(|s| format!("(A;CIIO;GR;;;{s})(A;;KR;;;{s})")).collect();
    Some(format!("{}{ace}{}", &sddl[..at], &sddl[at..]))
}
/// Make a key of the user that isn't there yet, readable by apps.
fn make_key(key: &str) {
    const DACL: u32 = 4;
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(HKEY_CURRENT_USER, wz(key).as_ptr(), 0, KEY_READ, &mut k) == 0 {
            RegCloseKey(k);
            return;
        }
        if RegCreateKeyExW(HKEY_CURRENT_USER, wz(key).as_ptr(), 0, null(), 0, KEY_READ | KEY_WRITE | 0x4_0000 /*WRITE_DAC*/, null_mut(), &mut k, null_mut()) != 0 {
            return;
        }
        let mut n = 0u32;
        RegGetKeySecurity(k, DACL, null_mut(), &mut n);
        let mut sd = vec![0u64; n as usize / 8 + 1];
        let (mut s, mut new) = (null_mut(), null_mut());
        if n > 0 && RegGetKeySecurity(k, DACL, sd.as_mut_ptr() as *mut c_void, &mut n) == 0 && ConvertSecurityDescriptorToStringSecurityDescriptorW(sd.as_ptr() as *const c_void, 1, DACL, &mut s, null_mut()) != 0 {
            if let Some(t) = with_readers(&from_ptr(s)) {
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(wz(&t).as_ptr(), 1, &mut new, null_mut()) != 0 {
                    RegSetKeySecurity(k, DACL, new);
                    LocalFree(new as _);
                }
            }
            LocalFree(s as _);
        }
        RegCloseKey(k);
    }
}

/// Tell the running input methods.
fn changed(page: u8) {
    let mark = |key: &str| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
        make_key(key);
        set_dword(HKEY_CURRENT_USER, key, "MoSetting", now);
        now
    };
    if page == JA {
        const JPN: &str = "Software\\Microsoft\\InputMethod\\Settings\\JPN";
        mark("Software\\Microsoft\\InputMethod\\JPN\\roaming\\mon");
        put(&At::Dw(JPN, "Setting"), hkcu(JPN, "Setting").unwrap_or(0).wrapping_add(1));
        announce(tr!("touch keyboard"));
    } else if page == KOREAN {
        let now = mark("Software\\Microsoft\\InputMethod\\KOR\\roaming\\mon");
        put(&At::Dw(IMEKR, "Timestamp"), now);
    }
    type Publish = unsafe extern "system" fn(u64, *const c_void, *const c_void, u32, *const c_void) -> i32;
    if let Some(f) = dynproc("ntdll.dll", b"RtlPublishWnfStateData\0") {
        const WNF_SHEL_TEXT_INPUT_SETTING_CHANGED: u64 = 0x0d83_063e_a3b8_4875;
        unsafe { std::mem::transmute::<*const c_void, Publish>(f)(WNF_SHEL_TEXT_INPUT_SETTING_CHANGED, null(), null(), 0, null()) };
    }
}

// ------------------------------------------------------------------ the pages
#[derive(Clone)]
struct Data {
    page: u8,
    /// Among the user's keyboards.
    have: bool,
    /// Its files are on this PC.
    here: bool,
    opts: Arc<Vec<Opt>>,
    /// Value of each option, and whether a policy sets it.
    v: Vec<(Option<u32>, bool)>,
}
fn read<const PAGE: u8>() -> Data {
    let ime = ime_of(PAGE);
    let opts = options(PAGE);
    let locked = |o: &Opt| o.policy.as_ref().is_some_and(|(k, n)| [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].iter().any(|r| reg_get_dword(*r, k, n).is_some()));
    Data {
        page: PAGE,
        have: languages().iter().any(|l| l.inputs.iter().any(|i| i.0.eq_ignore_ascii_case(ime.id))),
        here: reg_get_string(HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Microsoft\\CTF\\TIP\\{}\\LanguageProfile\\0x0000{}\\{}", &ime.id[5..43], &ime.id[..4], &ime.id[43..]), "Description").is_some(),
        v: opts.iter().map(|o| (get(&o.at, o.def), locked(o))).collect(),
        opts: Arc::new(opts),
    }
}
const ADD: u32 = 1;
const RESET: u32 = 2;
const OPT0: u32 = 100;

fn draw(d: &Data, p: &mut Pen) {
    let ime = ime_of(d.page);
    if !d.have {
        p.section(ime.name);
        if d.here {
            p.native_row(tr!("Add this input method"), tr!("It isn't one of your keyboards"), 0, Ctl::Button(tr!("Add").into()), true, ADD);
        } else {
            p.para(tr!("The files of this input method aren't on this PC. They come with the basic typing of its language."), p.t.dim);
            p.nav_row(tr!("Install basic typing"), "", 0, go(&format!("LanguageOptions/{}", ime.tag)));
        }
        return;
    }
    for (i, (o, (v, locked))) in d.opts.iter().zip(&d.v).enumerate() {
        if !o.section.is_empty() {
            p.section(o.section);
        }
        let ctl = match (&o.kind, v) {
            (Kind::Flip(_, off), v) => Ctl::Switch(v.is_some_and(|v| v != *off)),
            (Kind::Pick(c), Some(v)) => Ctl::Combo(c.iter().find(|x| x.0 == *v).map_or(tr!("Custom"), |x| x.1).into()),
            (Kind::Pick(_), None) => Ctl::Combo(String::new()),
        };
        let desc = if *locked { tr!("Set by your organization") } else if v.is_none() { NOT_YET } else { o.desc };
        p.native_row(o.name, desc, o.level, ctl, v.is_some() && !locked, OPT0 + i as u32);
    }
    let app = |p: &mut Pen, name: &str, desc: &str, exe: &str, args: &str| {
        let exe = tool_path(exe);
        if path_exists(&exe) {
            p.nav_row(name, desc, 0, Hot::Act(Action::Run(format!("\"{exe}\" {args}").trim_end().into())));
        }
    };
    if d.page < FUZZY {
        p.section(tr!("More"));
    }
    match d.page {
        JA => {
            app(p, tr!("User dictionary"), tr!("Your own words"), "IME\\IMEJP\\IMJPDCT.EXE", "");
            app(p, tr!("Advanced settings"), tr!("Character set, dictionaries, key and color settings"), "IME\\IMEJP\\IMJPUEX.EXE", "/SYSSET");
            p.nav_row(tr!("Clear the input history"), tr!("Only Windows' own page can: opens Windows Settings"), 0, windows("ms-settings:regionlanguage-jpnime"));
        }
        PINYIN => {
            p.nav_row(tr!("Fuzzy pinyin"), tr!("Sounds that count as the same"), 0, go("Ime/Pinyin/Fuzzy"));
            p.nav_row(tr!("Domain lexicons"), tr!("Words of 49 areas"), 0, go("Ime/Pinyin/Lexicon"));
            p.nav_row(tr!("User-defined phrases"), tr!("Only Windows' own page can edit them: opens Windows Settings"), 0, windows("ms-settings:regionlanguage-chsime-pinyin-udp"));
        }
        WUBI => p.nav_row(tr!("User-defined phrases"), tr!("Only Windows' own page can edit them: opens Windows Settings"), 0, windows("ms-settings:regionlanguage-chsime-wubi-udp")),
        BOPOMOFO => {
            app(p, tr!("User-defined phrases"), "", "IME\\SHARED\\IMCCPHR.exe", "/PHRUI /TC /TIP{B115690A-EA02-48D5-A231-E3578D2FDF80} /PROF{B2F9C502-1742-11D4-9790-0080C882687E} /TERM");
            app(p, tr!("Advanced settings"), tr!("Fuzzy sounds, key settings and more"), "IME\\IMETC\\IMTCPROP.exe", "/NPH /SYSSET");
        }
        _ => {}
    }
    if (BOPOMOFO..=QUICK).contains(&d.page) {
        p.nav_row(tr!("How to use this input method"), "", 0, open("https://go.microsoft.com/fwlink/?LinkID=2055137"));
    }
    if d.page >= FUZZY {
        p.gap(8);
    }
    p.native_row(tr!("Restore the default settings"), if d.page < FUZZY { tr!("Of this input method. Your words and phrases stay") } else { tr!("Of this page") }, 0, Ctl::Button(tr!("Restore").into()), true, RESET);
}
fn act(d: &Data, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    let page = d.page;
    match id {
        ADD => job(move || add(hwnd, ime_of(page))),
        RESET => {
            if !dialogs::confirm(hwnd, tr!("Restore default settings"), tr!("Set every option of this page back to what Windows starts with?")) {
                return None;
            }
            let d = d.clone();
            job(move || {
                for (o, v) in d.opts.iter().zip(&d.v) {
                    // choosing the version isn't part of its settings
                    if v.0.is_some_and(|v| v != o.def) && !v.1 && !matches!(o.at, At::Older(..)) {
                        put(&o.at, o.def);
                    }
                }
                changed(page);
            })
        }
        _ => {
            let i = id.checked_sub(OPT0)? as usize;
            let (o, old) = (d.opts.get(i)?, d.v.get(i)?.0?);
            let new = match &o.kind {
                Kind::Flip(on, off) => if old == *off { *on } else { *off },
                Kind::Pick(c) => c[choose(hwnd, x, y, &c.iter().map(|x| x.1.to_string()).collect::<Vec<_>>(), c.iter().position(|x| x.0 == old))?].0,
            };
            let opts = d.opts.clone();
            job(move || {
                let o = &opts[i];
                if let Some(Err(e)) = o.also.map(|f| f(new)) {
                    return dialogs::error(hwnd, e);
                }
                if !put(&o.at, new) {
                    dialogs::error(hwnd, tr!("Windows didn't let this setting be changed."));
                }
                changed(page);
            })
        }
    }
}
/// Among the user's keyboards, with its language.
fn add(hwnd: HWND, ime: &Ime) {
    let mut all: Vec<String> = languages().into_iter().map(|l| l.tag).collect();
    let fits = |t: &String| ime.langs.iter().any(|l| t.to_ascii_lowercase().starts_with(l));
    // of its own region first: the profile is registered for that language
    let tag = all.iter().find(|t| cap_tag(t) == cap_tag(ime.tag)).or_else(|| all.iter().find(|t| fits(t))).cloned();
    let tag = tag.unwrap_or_else(|| {
        all.push(ime.tag.into());
        set_languages(&all);
        ime.tag.into()
    });
    if !add_input(&tag, ime.id) {
        dialogs::error(hwnd, tr!("Windows didn't add the input method."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_encodings() {
        assert_eq!(put_bits(0x150200, 0x30000, 2), 0x160200);
        assert_eq!(get_bits(0x150200, 0x30000), 1);
        assert_eq!(put_bits(0, 0xF00, 0xF), 0xF00);
        assert_eq!(put_bits(0xFFF, 0xF0, 0), 0xF0F);
        assert_eq!((number("0x00020010"), number("7"), number("x")), (Some(0x20010), Some(7), None));
        assert_eq!(font_parts(&font_text("14.00", "SimSun")), Some(("14.00", "SimSun")));
        assert_eq!(font_parts("rubbish"), None);
        assert_eq!((size_index(&SIZES_NEW, "16"), size_index(&SIZES_OLD, "13.50"), size_index(&SIZES_OLD, "9")), (Some(1), Some(1), None));
        assert!(no_switch_key(0x12) && !no_switch_key(0x10) && !no_switch_key(2) && !no_switch_key(0x13));
        let s = with_readers("D:AI(A;CIID;KA;;;SY)").unwrap();
        assert!(s.starts_with("D:AI(A;CIIO;GR;;;AC)(A;;KR;;;AC)") && s.ends_with("(A;CIID;KA;;;SY)"));
    }
    #[test]
    fn ime_tables() {
        for i in &IMES {
            assert_eq!((i.id.len(), &i.id[4..6], &i.id[43..44]), (81, ":{", "{"));
            assert_eq!(page_of_uri(i.uri), Some(i.key));
            assert!(title(i.key).is_some());
        }
        for page in JA..=LEXICON {
            for o in options(page) {
                if let Kind::Pick(c) = &o.kind {
                    assert!(c.iter().any(|x| x.0 == o.def), "{}", o.name);
                }
            }
        }
    }
}
