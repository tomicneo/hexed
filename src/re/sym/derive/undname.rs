//! Readable names of C++ types from their encoded form in run-time type information.
//!
//! Only as much of the scheme as type names need. Anything unusual gives `None`, and the
//! encoded name is then shown as it is.

/// `.?AVFoo@bar@@` to `bar::Foo`.
pub fn msvc(raw: &str) -> Option<String> {
    let mut p = Parser { rest: raw.strip_prefix('.')?, names: vec![], types: vec![], depth: 0, budget: 1 << 14 };
    let name = p.ty()?;
    (p.rest.is_empty() && !name.is_empty()).then_some(name)
}

struct Parser<'a> {
    rest: &'a str,
    /// Earlier names and argument types, which later ones refer to by digit.
    names: Vec<String>,
    types: Vec<String>,
    depth: u32,
    /// Characters left to produce. References to references grow without bound.
    budget: usize,
}

impl Parser<'_> {
    fn next(&mut self) -> Option<char> {
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }
    fn eat(&mut self, s: &str) -> bool {
        match self.rest.strip_prefix(s) {
            Some(r) => {
                self.rest = r;
                true
            }
            None => false,
        }
    }
    fn spend(&mut self, s: String) -> Option<String> {
        self.budget = self.budget.checked_sub(s.len() + 1)?;
        Some(s)
    }

    fn remember(list: &mut Vec<String>, s: &str) {
        if list.len() < 10 && !list.iter().any(|x| x == s) {
            list.push(s.into());
        }
    }

    fn number(&mut self) -> Option<i64> {
        let negative = self.eat("?");
        let c = self.next()?;
        let n = if let Some(d) = c.to_digit(10) {
            d as i64 + 1
        } else {
            let mut n = 0i64;
            let mut c = c;
            while c != '@' {
                n = n.wrapping_mul(16).wrapping_add((c as i64 - 'A' as i64).clamp(-1, 16));
                if !('A'..='P').contains(&c) {
                    return None;
                }
                c = self.next()?;
            }
            n
        };
        Some(if negative { n.wrapping_neg() } else { n })
    }

    /// Scopes from the inside out, ended by `@`.
    fn qualified(&mut self) -> Option<String> {
        let mut parts = vec![];
        while !self.eat("@") {
            parts.push(self.component()?);
        }
        parts.reverse();
        let s = (!parts.is_empty()).then(|| parts.join("::"))?;
        self.spend(s)
    }

    fn component(&mut self) -> Option<String> {
        if let Some(d) = self.rest.chars().next()?.to_digit(10) {
            self.next();
            return self.names.get(d as usize).cloned();
        }
        if self.eat("?$") {
            return self.template();
        }
        if self.rest.starts_with("?A") {
            let end = self.rest.find('@')?;
            self.rest = &self.rest[end + 1..];
            Self::remember(&mut self.names, "`anonymous namespace'");
            return Some("`anonymous namespace'".into());
        }
        if self.eat("?") {
            // Inside a function: a block number, then the function's own encoded name.
            self.number()?;
            return self.eat("?").then(|| self.function())?;
        }
        let end = self.rest.find('@').filter(|&e| e > 0)?;
        let s = self.rest[..end].to_string();
        if s.chars().any(|c| c.is_control() || matches!(c, ' ' | '?')) {
            return None;
        }
        self.rest = &self.rest[end + 1..];
        Self::remember(&mut self.names, &s);
        self.spend(s)
    }

    fn template(&mut self) -> Option<String> {
        self.nested(|p| {
            // References inside a template start afresh.
            let outer = (std::mem::take(&mut p.names), std::mem::take(&mut p.types));
            let name = p.component();
            let mut args = vec![];
            let mut ok = name.is_some();
            while ok && !p.eat("@") {
                match p.argument() {
                    Some(a) => args.push(a),
                    None => ok = false,
                }
            }
            (p.names, p.types) = outer;
            if !ok {
                return None;
            }
            args.retain(|a| !a.is_empty());
            let s = format!("{}<{}>", name?, args.join(", "));
            Self::remember(&mut p.names, &s);
            p.spend(s)
        })
    }

    fn argument(&mut self) -> Option<String> {
        if self.eat("$0") {
            return self.number().map(|n| n.to_string());
        }
        // Empty packs.
        for s in ["$$V", "$$Z", "$S"] {
            if self.eat(s) {
                return Some(String::new());
            }
        }
        if self.eat("$M") {
            self.ty()?;
            return self.argument();
        }
        self.listed()
    }

    /// A type in a list, where long ones can be referred to again.
    fn listed(&mut self) -> Option<String> {
        if let Some(d) = self.rest.chars().next()?.to_digit(10) {
            self.next();
            return self.types.get(d as usize).cloned();
        }
        let before = self.rest.len();
        let t = self.ty()?;
        if before - self.rest.len() > 1 {
            Self::remember(&mut self.types, &t);
        }
        Some(t)
    }

    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.depth += 1;
        let r = if self.depth < 40 { f(self) } else { None };
        self.depth -= 1;
        r
    }

    fn cv(&mut self) -> Option<&'static str> {
        while self.eat("E") || self.eat("F") || self.eat("I") {}
        Some(match self.next()? {
            'A' => "",
            'B' => "const ",
            'C' => "volatile ",
            'D' => "const volatile ",
            _ => return None,
        })
    }

    fn ty(&mut self) -> Option<String> {
        self.nested(Self::ty_inner)
    }

    fn ty_inner(&mut self) -> Option<String> {
        let simple = |s: &str| Some(s.to_string());
        match self.next()? {
            'C' => simple("signed char"),
            'D' => simple("char"),
            'E' => simple("unsigned char"),
            'F' => simple("short"),
            'G' => simple("unsigned short"),
            'H' => simple("int"),
            'I' => simple("unsigned int"),
            'J' => simple("long"),
            'K' => simple("unsigned long"),
            'M' => simple("float"),
            'N' => simple("double"),
            'O' => simple("long double"),
            'X' => simple("void"),
            '_' => simple(match self.next()? {
                'D' => "__int8",
                'E' => "unsigned __int8",
                'F' => "__int16",
                'G' => "unsigned __int16",
                'H' => "__int32",
                'I' => "unsigned __int32",
                'J' => "__int64",
                'K' => "unsigned __int64",
                'N' => "bool",
                'Q' => "char8_t",
                'S' => "char16_t",
                'U' => "char32_t",
                'W' => "wchar_t",
                _ => return None,
            }),
            'V' | 'U' | 'T' => self.qualified(),
            'W' => {
                self.next()?;
                self.qualified()
            }
            '?' => {
                let cv = self.cv()?;
                Some(format!("{cv}{}", self.ty()?))
            }
            c @ ('P' | 'Q' | 'R' | 'S' | 'A' | 'B') => {
                let mark = if matches!(c, 'A' | 'B') { "&" } else { "*" };
                self.pointer(mark, if matches!(c, 'Q' | 'S') { " const" } else { "" })
            }
            '$' => {
                if self.eat("$Q") {
                    self.pointer("&&", "")
                } else if self.eat("$C") {
                    let cv = self.cv()?;
                    Some(format!("{cv}{}", self.ty()?))
                } else if self.eat("$T") {
                    simple("std::nullptr_t")
                } else if self.eat("$A6") {
                    self.signature("")
                } else if self.eat("$Y") {
                    self.qualified()
                } else if self.eat("$B") {
                    self.ty()
                } else {
                    None
                }
            }
            'Y' => {
                let n = self.number().filter(|n| (1..8).contains(n))?;
                let dims: Vec<String> = (0..n).map(|_| self.number().map(|d| format!("[{d}]"))).collect::<Option<_>>()?;
                Some(format!("{}{}", self.ty()?, dims.concat()))
            }
            _ => None,
        }
    }

    fn pointer(&mut self, mark: &str, suffix: &str) -> Option<String> {
        while self.eat("E") || self.eat("F") || self.eat("I") {}
        if self.eat("6") {
            return self.signature(&format!("({mark}{suffix})"));
        }
        if self.eat("8") {
            let class = self.qualified()?;
            self.cv()?;
            return self.signature(&format!("({class}::{mark}{suffix})"));
        }
        let cv = self.cv()?;
        let t = self.ty()?;
        let s = format!("{cv}{t}{}{mark}{suffix}", if t.ends_with(['*', '&']) { "" } else { " " });
        self.spend(s)
    }

    /// Calling convention, result and arguments, around `name`.
    fn signature(&mut self, name: &str) -> Option<String> {
        self.next()?;
        let result = if self.eat("@") { String::new() } else { self.ty()? + " " };
        let mut args = vec![];
        if !self.eat("X") {
            while !self.eat("@") {
                if self.eat("Z") {
                    args.push("...".into());
                    return self.spend(format!("{result}{name}({})", args.join(", ")));
                }
                args.push(self.listed()?);
            }
        }
        (self.eat("Z") || self.eat("_E")).then_some(())?;
        self.spend(format!("{result}{name}({})", args.join(", ")))
    }

    /// The encoded name of a whole function, after its first `?`. Gives just the name.
    fn function(&mut self) -> Option<String> {
        self.nested(|p| {
            let head = if p.eat("?0") {
                "constructor"
            } else if p.eat("?1") {
                "destructor"
            } else if p.eat("?R") {
                "operator()"
            } else {
                ""
            };
            // A nested `?name` where the scheme allows special names.
            p.eat("?");
            let mut name = p.qualified()?;
            if !head.is_empty() {
                name = format!("{name}::{head}");
            }
            match p.next()? {
                'Y' | 'C' | 'D' | 'K' | 'L' | 'S' | 'T' | 'Z' => {}
                'A' | 'B' | 'E' | 'F' | 'I' | 'J' | 'M' | 'N' | 'Q' | 'R' | 'U' | 'V' => {
                    p.cv()?;
                }
                _ => return None,
            }
            p.signature("")?;
            Some(name)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_types() {
        let t = |s: &str| msvc(s).unwrap_or_default();
        assert_eq!(t(".?AVtype_info@@"), "type_info");
        assert_eq!(t(".?AUBase@app@@"), "app::Base");
        assert_eq!(t(".?AVbad_alloc@std@@"), "std::bad_alloc");
        assert_eq!(t(".?AV?$vector@HV?$allocator@H@std@@@std@@"), "std::vector<int, std::allocator<int>>");
        assert_eq!(t(".?AV?$basic_string@DU?$char_traits@D@std@@V?$allocator@D@2@@std@@"), "std::basic_string<char, std::char_traits<char>, std::allocator<char>>");
        assert_eq!(t(".?AVImpl@?A0x1234abcd@@"), "`anonymous namespace'::Impl");
        assert_eq!(t(".?AV<lambda_1>@?1??main@@YAHXZ@"), "main::<lambda_1>");
        assert_eq!(t(".?AV?$array@H$0BA@@@"), "array<int, 16>");
        assert_eq!(t(".PEAD"), "char *");
        assert_eq!(t(".P6AXH@Z"), "void (*)(int)");
        assert_eq!(t(".?AV?$function@$$A6AXPEAX@Z@std@@"), "std::function<void (void *)>");
    }

    #[test]
    fn nonsense_and_bombs_end_quickly() {
        for s in ["", ".", ".?AV", ".?AV@@", ".?AVFoo@", ".?AV?$a@", ".?AV0@@", ".?AV?1??@@", ".PEAPEAPEA"] {
            assert_eq!(msvc(s), None, "{s}");
        }
        let _ = msvc(&format!(".{}", "?AV?$a@".repeat(5000)));
        let mut bomb = String::from(".?AV?$a@P6AXU?$b@HHHHHHHHH@@");
        (0..10).for_each(|_| bomb.push_str("U?$c@0123456789@@"));
        let _ = msvc(&bomb);
    }
}
