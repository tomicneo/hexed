//! Helpers of the compiler in 32-bit code, which take and return values in ways of their own: whoever
//! reads the source wrote `a / b` there. Their names are without the underscores in front.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Helper {
    /// What it does, in p-code. The return address is on top of the stack.
    Does(&'static str),
    /// Takes so many doubles and returns one.
    Math(usize),
}

/// Two numbers of 64 bits on the stack, which the helper takes away.
macro_rules! two {
    ($does:literal) => {
        concat!("a:8 = *:8 (ESP + 4); b:8 = *:8 (ESP + 12); ", $does, " EAX = r:4; EDX = r(4); ESP = ESP + 20;")
    };
}

/// One in edx and eax, and how far to move it in cl.
macro_rules! shift {
    ($does:literal) => {
        concat!("a:8 = (zext(EDX) << 32) | zext(EAX); ", $does, " EAX = r:4; EDX = r(4); ESP = ESP + 4;")
    };
}

/// A number with a fraction as one without.
macro_rules! whole {
    ($from:literal) => {
        concat!("r:8 = trunc(", $from, "); EAX = r:4; EDX = r(4); ESP = ESP + 4;")
    };
}

pub fn of(name: &str) -> Option<Helper> {
    Some(Helper::Does(match name {
        "allmul" => two!("r:8 = a * b;"),
        "alldiv" => two!("r:8 = a s/ b;"),
        "allrem" => two!("r:8 = a s% b;"),
        "aulldiv" => two!("r:8 = a / b;"),
        "aullrem" => two!("r:8 = a % b;"),
        "alldvrm" => two!("r:8 = a s/ b; q:8 = a s% b; ECX = q:4; EBX = q(4);"),
        "aulldvrm" => two!("r:8 = a / b; q:8 = a % b; ECX = q:4; EBX = q(4);"),
        "allshl" => shift!("r:8 = a << CL;"),
        "allshr" => shift!("r:8 = a s>> CL;"),
        "aullshr" => shift!("r:8 = a >> CL;"),
        // Off the top of the coprocessor's stack.
        "ftol" | "ftol2" | "ftol2_sse" => concat!(whole!("ST0"), " ST0 = ST1; ST1 = ST2; ST2 = ST3; ST3 = ST4; ST4 = ST5; ST5 = ST6; ST6 = ST7;"),
        "dtol3" | "dtoul3" => whole!("XMM0_Qa"),
        "ftol3" | "ftoul3" => whole!("XMM0_Da"),
        "dtoui3" => "r:8 = trunc(XMM0_Qa); EAX = r:4; ESP = ESP + 4;",
        "ftoui3" => "r:8 = trunc(XMM0_Da); EAX = r:4; ESP = ESP + 4;",
        "ltod3" => "r:8 = (zext(EDX) << 32) | zext(ECX); XMM0_Qa = int2float(r); ESP = ESP + 4;",
        "ultod3" => "r:9 = (zext(EDX) << 32) | zext(ECX); XMM0_Qa = int2float(r); ESP = ESP + 4;",
        "libm_sse2_sqrt_precise" => "XMM0_Qa = sqrt(XMM0_Qa); ESP = ESP + 4;",
        _ => {
            let what = name.strip_prefix("libm_sse2_")?;
            return Some(Helper::Math(if what.starts_with("pow") || what.starts_with("atan2") || what.starts_with("fmod") { 2 } else { 1 }));
        }
    }))
}

pub const MATH: &str = "__sse2";

/// Reads doubles from the first two registers for them and returns in the first.
pub const MODEL: &str = r#"<prototype name="__sse2" extrapop="4" stackshift="4">
<input>
<pentry minsize="4" maxsize="8" metatype="float"><register name="XMM0_Qa"/></pentry>
<pentry minsize="4" maxsize="8" metatype="float"><register name="XMM1_Qa"/></pentry>
<pentry minsize="1" maxsize="500" align="4"><addr offset="4" space="stack"/></pentry>
</input>
<output killedbycall="true"><pentry minsize="4" maxsize="8" metatype="float"><register name="XMM0_Qa"/></pentry></output>
<unaffected><varnode space="ram" offset="0" size="4"/><register name="ESP"/><register name="EBP"/><register name="ESI"/><register name="EDI"/><register name="EBX"/><register name="DF"/><register name="FS_OFFSET"/></unaffected>
<killedbycall><register name="EAX"/><register name="ECX"/><register name="EDX"/></killedbycall>
</prototype>"#;
