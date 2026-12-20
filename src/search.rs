//! Motor de búsqueda de programas (sin UI).
//!
//! Estructura: **arreglo de sufijos** sobre los nombres normalizados. Se ordenan
//! alfabéticamente todas las posiciones de todos los nombres ("visual studio code",
//! "isual studio code", …, "code"), así "empieza con" y "contiene" son un rango
//! contiguo que se encuentra con dos búsquedas binarias: O(m·log S) por palabra de
//! la consulta (m = largo de la palabra, S = cantidad de sufijos), sin recorrer la
//! lista. Cada sufijo sabe si arranca al inicio del nombre, de una palabra o en el
//! medio, y eso da el puntaje. Las iniciales ("vsc" → Visual Studio Code) tienen su
//! propio arreglo ordenado.
//!
//! - Varias palabras: se intersectan (todas tienen que aparecer) con arreglos de
//!   marcas por generación: nada se limpia ni se asigna por tecla.
//! - Subsecuencia (letras salteadas, lo único que no se indexa así): sólo como
//!   respaldo cuando hay pocos resultados, filtrada antes por una máscara de 64 bits
//!   con los caracteres de cada nombre (un AND descarta casi todo).
//! - Incremental: pila de resultados por prefijo; borrar una letra es O(1).

/// Normaliza para buscar: minúsculas y sin tildes (mismo criterio para índice y consulta).
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            c => c,
        })
        .collect()
}

/// Bit por carácter: a-z → 0..26, 0-9 → 26..36, el resto en 36..64. Espacios no cuentan.
#[inline]
fn char_bit(b: u8) -> u64 {
    match b {
        b'a'..=b'z' => 1 << (b - b'a'),
        b'0'..=b'9' => 1 << (26 + b - b'0'),
        b' ' => 0,
        _ => 1 << (36 + (b % 28)),
    }
}

fn mask_of(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |m, &b| m | char_bit(b))
}

const S_PREFIX: u16 = 1000; // el nombre empieza con la palabra
const S_WORD: u16 = 800; // una palabra del nombre empieza con ella
const S_INITIALS: u16 = 700; // iniciales
const S_SUBSTR: u16 = 500; // aparece en el medio
/// Con menos resultados que esto se prueba además la subsecuencia.
const FUZZY_BELOW: usize = 8;

pub struct Entry {
    key: Box<[u8]>,
    initials: Box<[u8]>,
    mask: u64,
    /// Lanzamientos desde el panel (sube en el ranking).
    pub uses: u32,
}

fn word_starts(key: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut prev = false;
    for (i, &b) in key.iter().enumerate() {
        let alnum = b.is_ascii_alphanumeric() || b >= 0xC0 || (b >= 0x80 && prev);
        if alnum && !prev {
            out.push(i);
        }
        prev = alnum;
    }
    out
}

impl Entry {
    pub fn new(name: &str) -> Entry {
        let key = fold(name).into_bytes();
        let initials: Vec<u8> = word_starts(&key).iter().map(|&i| key[i]).collect();
        Entry { mask: mask_of(&key), key: key.into(), initials: initials.into(), uses: 0 }
    }

    /// Subsecuencia con penalización por huecos (respaldo difuso).
    fn subsequence(&self, tok: &[u8]) -> Option<u32> {
        let k = &self.key[..];
        let (mut i, mut gaps) = (0usize, 0u32);
        for &c in tok {
            let start = i;
            while i < k.len() && k[i] != c {
                i += 1;
            }
            if i == k.len() {
                return None;
            }
            gaps += (i - start) as u32;
            i += 1;
        }
        Some(300u32.saturating_sub(gaps * 8).max(20))
    }

    #[inline]
    fn rank(&self, score: u32, idx: u32) -> u64 {
        // Más usos suben (~log2 sin flotantes); nombres cortos ganan a igualdad.
        let s = (score + (32 - self.uses.leading_zeros()) * 40).saturating_sub(self.key.len() as u32);
        ((s as u64) << 32) | (u32::MAX - idx) as u64
    }
}

/// Un sufijo: entrada, posición y puntaje base según dónde arranca. 8 bytes.
#[derive(Clone, Copy)]
struct Suf {
    entry: u32,
    pos: u16,
    base: u16,
}

/// Rango de `arr` cuyos elementos empiezan con `tok`: dos búsquedas binarias.
#[inline]
fn prefix_range<'a, T>(arr: &[T], tok: &[u8], key: impl Fn(&T) -> &'a [u8]) -> std::ops::Range<usize> {
    let lo = arr.partition_point(|x| key(x) < tok);
    let hi = lo + arr[lo..].partition_point(|x| key(x).starts_with(tok));
    lo..hi
}

pub struct Searcher {
    pub entries: Vec<Entry>,
    /// Sufijos (en bordes de carácter, sin espacios) ordenados por su texto.
    sufs: Vec<Suf>,
    /// Entradas ordenadas por sus iniciales.
    inits: Vec<u32>,
    /// Pila incremental: (consulta normalizada, resultados ordenados).
    stack: Vec<(String, Vec<u32>)>,
    // Estado por entrada, válido sólo si su marca coincide con la generación actual.
    q_gen: Vec<u32>, // consulta en la que se tocó
    t_gen: Vec<u32>, // palabra de la consulta en la que se tocó
    acc: Vec<u32>,   // puntaje acumulado de las palabras ya completas
    best: Vec<u16>,  // mejor puntaje de la palabra actual
    hits: Vec<u8>,   // palabras completas que encontró
    qg: u32,
    tg: u32,
    // Listas reutilizadas (no se asigna por tecla salvo que crezcan).
    touched: Vec<u32>,
    cur: Vec<u32>,
    scratch: Vec<u64>,
}

impl Searcher {
    pub fn new(entries: Vec<Entry>) -> Searcher {
        let mut sufs = Vec::new();
        for (e, en) in entries.iter().enumerate() {
            let k = &en.key;
            let words = word_starts(k);
            for p in 0..k.len().min(u16::MAX as usize) {
                if (k[p] & 0xC0) == 0x80 || k[p] == b' ' {
                    continue; // mitad de un carácter UTF-8, o espacio
                }
                let base = if p == 0 {
                    S_PREFIX
                } else if words.binary_search(&p).is_ok() {
                    S_WORD
                } else {
                    S_SUBSTR
                };
                sufs.push(Suf { entry: e as u32, pos: p as u16, base });
            }
        }
        let key = |s: &Suf| &entries[s.entry as usize].key[s.pos as usize..];
        sufs.sort_unstable_by(|a, b| key(a).cmp(key(b)));
        let mut inits: Vec<u32> = (0..entries.len() as u32).collect();
        inits.sort_unstable_by(|&a, &b| entries[a as usize].initials.cmp(&entries[b as usize].initials));
        let n = entries.len();
        Searcher {
            entries,
            sufs,
            inits,
            stack: Vec::new(),
            q_gen: vec![0; n],
            t_gen: vec![0; n],
            acc: vec![0; n],
            best: vec![0; n],
            hits: vec![0; n],
            qg: 0,
            tg: 0,
            touched: Vec::new(),
            cur: Vec::new(),
            scratch: Vec::new(),
        }
    }

    /// Un lanzamiento más de la entrada `i` (cambia el ranking: invalida la pila).
    pub fn bump(&mut self, i: usize) {
        if let Some(e) = self.entries.get_mut(i) {
            e.uses += 1;
        }
        self.stack.clear();
    }

    pub fn suffixes(&self) -> usize {
        self.sufs.len()
    }

    /// Resultados para `query` (índices de `entries`, mejor primero). Vacío si no hay consulta.
    pub fn search(&mut self, query: &str) -> &[u32] {
        let q = fold(query.trim_start());
        if q.trim().is_empty() {
            self.stack.clear();
            return &[];
        }
        while self.stack.last().is_some_and(|(p, _)| !q.starts_with(p.as_str())) {
            self.stack.pop();
        }
        if self.stack.last().is_none_or(|(p, _)| *p != q) {
            let res = self.compute(&q);
            self.stack.push((q, res));
        }
        &self.stack.last().unwrap().1
    }

    /// Una palabra de la consulta: binarias en sufijos e iniciales; guarda el mejor
    /// puntaje por entrada y sólo deja pasar las que encontraron las palabras previas.
    fn match_token(&mut self, tok: &[u8], ti: u8) {
        self.tg = self.tg.wrapping_add(1);
        self.cur.clear();
        let Searcher { entries, sufs, inits, q_gen, t_gen, acc, best, hits, touched, cur, qg, tg, .. } = self;
        let mut visit = |e: u32, sc: u16| {
            let i = e as usize;
            if q_gen[i] != *qg {
                if ti != 0 {
                    return; // le faltó una palabra anterior
                }
                q_gen[i] = *qg;
                acc[i] = 0;
                hits[i] = 0;
                touched.push(e);
            } else if hits[i] != ti && t_gen[i] != *tg {
                return;
            }
            if t_gen[i] != *tg {
                t_gen[i] = *tg;
                best[i] = sc;
                cur.push(e);
            } else if sc > best[i] {
                best[i] = sc;
            }
        };
        let r = prefix_range(sufs, tok, |s| &entries[s.entry as usize].key[s.pos as usize..]);
        for s in &sufs[r] {
            visit(s.entry, s.base);
        }
        if tok.len() >= 2 {
            let r = prefix_range(inits, tok, |&e| &entries[e as usize].initials[..]);
            for &e in &inits[r] {
                visit(e, S_INITIALS);
            }
        }
        for &e in cur.iter() {
            let i = e as usize;
            acc[i] += best[i] as u32;
            hits[i] = ti + 1;
        }
    }

    fn compute(&mut self, q: &str) -> Vec<u32> {
        self.qg = self.qg.wrapping_add(1);
        self.touched.clear();
        let mut need = 0u8;
        for tok in q.split(' ').filter(|t| !t.is_empty()) {
            self.match_token(tok.as_bytes(), need);
            need += 1;
        }
        self.scratch.clear();
        for &e in &self.touched {
            let i = e as usize;
            if self.hits[i] == need {
                self.scratch.push(self.entries[i].rank(self.acc[i], e));
            }
        }
        // Respaldo difuso sólo si hay pocos resultados (y filtrado por máscara).
        if self.scratch.len() < FUZZY_BELOW {
            let qmask = mask_of(q.as_bytes());
            for (i, en) in self.entries.iter().enumerate() {
                if en.mask & qmask != qmask || (self.q_gen[i] == self.qg && self.hits[i] == need) {
                    continue;
                }
                let tot: Option<u32> = q.split(' ').filter(|t| !t.is_empty()).map(|t| en.subsequence(t.as_bytes())).sum();
                if let Some(t) = tot {
                    self.scratch.push(en.rank(t, i as u32));
                }
            }
        }
        self.scratch.sort_unstable_by(|a, b| b.cmp(a));
        self.scratch.iter().map(|&p| u32::MAX - p as u32).collect()
    }
}

// ---------------------------------------------------------------- benchmark

/// Barrido lineal (el algoritmo anterior): todas las entradas, en cada tecla.
fn linear(entries: &[Entry], q: &str) -> Vec<u32> {
    let q = fold(q);
    let toks: Vec<&[u8]> = q.split(' ').filter(|t| !t.is_empty()).map(str::as_bytes).collect();
    if toks.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<u64> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let k = &e.key[..];
        let mut tot = 0u32;
        let mut ok = true;
        for t in &toks {
            let s = if k.starts_with(t) {
                1000
            } else if k.windows(t.len()).any(|w| w == *t) {
                500
            } else if let Some(s) = e.subsequence(t) {
                s
            } else {
                ok = false;
                break;
            };
            tot += s;
        }
        if ok {
            v.push(e.rank(tot, i as u32));
        }
    }
    v.sort_unstable_by(|a, b| b.cmp(a));
    v.iter().map(|&p| u32::MAX - p as u32).collect()
}

fn time_session(typed: &[&str], reps: u32, mut f: impl FnMut(&str) -> usize) -> f64 {
    let t = std::time::Instant::now();
    let mut sink = 0;
    for _ in 0..reps {
        for q in typed {
            sink += f(q);
        }
    }
    std::hint::black_box(sink);
    t.elapsed().as_nanos() as f64 / (reps as f64 * typed.len() as f64)
}

/// `glassdock.exe --bench-search`: compara el arreglo de sufijos contra el barrido
/// lineal, con las apps reales y con un índice sintético grande.
pub fn bench(names: &[String]) -> String {
    use std::time::Instant;
    let typed = ["v", "vs", "vsc", "vs", "v", "", "c", "ca", "cal", "calc", "", "co", "cou", "coun", "count", "counter", "counter s", "counter st", "", "x", "xb", "xbo", "xbox", "", "wo", "wor", "word"];
    let mut out = String::new();
    for (label, list) in [("reales", names.to_vec()), ("sintético", synth(names, 50_000))] {
        let t = Instant::now();
        let mut s = Searcher::new(list.iter().map(|n| Entry::new(n)).collect());
        let build = t.elapsed();
        let reps = if list.len() > 1000 { 20 } else { 2000 };
        let idx = time_session(&typed, reps, |q| s.search(q).len());
        let lin = time_session(&typed, reps, |q| linear(&s.entries, q).len());
        out += &format!(
            "{label}: {} programas, {} sufijos, índice en {:?}\n  por tecla: sufijos {:.1} µs | lineal {:.1} µs ({:.1}x)\n",
            list.len(),
            s.suffixes(),
            build,
            idx / 1000.0,
            lin / 1000.0,
            lin / idx.max(1.0)
        );
        if label == "reales" {
            for q in ["vsc", "calc", "counter st", "xbox", "word", "ps", "code", "notas"] {
                s.search("");
                let r: Vec<&str> = s.search(q).iter().take(3).map(|&i| list[i as usize].as_str()).collect();
                out += &format!("    {q:>11} → {}\n", r.join(" | "));
            }
        }
    }
    out
}

/// Índice grande de prueba: los nombres reales con sufijos numéricos.
fn synth(names: &[String], n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{} {}", names[i % names.len()], i / names.len())).collect()
}
