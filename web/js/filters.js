// Фильтры чата: цензура мата и замены слов на картинки.
// Перенесён из версии 1 без изменений, кроме названий групп мата (их текст — из словаря, см. ниже).
// Общий для оверлея, «чата для себя», панели и тестов (node:vm): без DOM и без сети.
// Работает в OBS (Chromium 103) — никаких новых возможностей JS.
(() => {
  const G = typeof window !== 'undefined' ? window : globalThis;

  // ---------------------------------------------------------------- группы мата
  const CENSOR_GROUPS = [
    { id: 'hui', title: 'Хуй и производные', examples: ['хуй', 'нахуй', 'похуй', 'хуйня', 'охуеть', 'хуёвый'], defaultOn: true },
    { id: 'pizd', title: 'Пизда и производные', examples: ['пизда', 'пиздец', 'спиздил', 'распиздяй', 'пздц', 'манда'], defaultOn: true },
    { id: 'eb', title: 'Ебать и производные', examples: ['ебать', 'заебал', 'ёбаный', 'долбоёб', 'уёбок', 'съебаться'], defaultOn: true },
    { id: 'blya', title: 'Блядь', examples: ['бля', 'блять', 'блядь', 'выблядок', 'блэт'], defaultOn: true },
    { id: 'mudak', title: 'Мудак', examples: ['мудак', 'мудила', 'мудозвон'], defaultOn: true },
    { id: 'pidor', title: 'Пидор', examples: ['пидор', 'пидорас', 'пидарас', 'пидр'], defaultOn: true },
    { id: 'gandon', title: 'Гандон', examples: ['гандон', 'гондон'], defaultOn: true },
    { id: 'zalupa', title: 'Залупа', examples: ['залупа', 'залупаться'], defaultOn: true },
    { id: 'suka', title: 'Сука', examples: ['сука', 'сучка', 'сучара', 'cyka'], defaultOn: true },
    { id: 'slurs', title: 'Оскорбления по расе и ориентации', examples: ['нигер', 'ниггер', 'nigger', 'faggot'], defaultOn: true },
    { id: 'shluha', title: 'Шлюха, шалава', examples: ['шлюха', 'шалава'], defaultOn: false },
    { id: 'govno', title: 'Говно, дерьмо, срать', examples: ['говно', 'дерьмо', 'насрать', 'обосрался'], defaultOn: false },
    { id: 'english', title: 'Английский мат', examples: ['fuck', 'shit', 'bitch', 'cunt', 'asshole'], defaultOn: false },
  ];

  // Названия групп видны на странице настроек: берём их из словаря (filters.censor.group.<id>),
  // а русское название выше — запасное (нет словаря, тесты в node:vm)
  for (const g of CENSOR_GROUPS) {
    const fallback = g.title;
    Object.defineProperty(g, 'title', {
      enumerable: true,
      configurable: true,
      get() {
        const I = G.I18n;
        const key = 'filters.censor.group.' + g.id;
        return I && typeof I.has === 'function' && I.has(key) ? I.t(key) : fallback;
      },
    });
  }

  // Шаблоны на маленьком языке: обычный RegExp, где каждая буква заменяется классом «похожих»
  // символов с повторами (х → х, x, h, kh, }{ …; «хуууй» тоже подходит), а «*» может стоять вместо любой буквы.
  // ‹…› — кусок RegExp как есть, без замены букв (например, «и» без украинской «і»);
  // «¡» после буквы — на её месте не может стоять маска-знак (п.дд, го.не — не мат).
  // pre — приставки (до двух подряд), root — корень от начала слова (после приставок), дальше — что угодно,
  // если корень сам не требует конца слова ($). lat — слово целиком латиницей (транслит), свои правила.
  // strong / latStrong — однозначные корни, которые ищутся и в середине слова («идинахуй», «нупиздец»).
  // Корень старается «съесть» ещё одну букву после главной части (бля‹т›, еб‹а›): так маска-точка
  // (бл.ть, е#ать) проверяется честно — она должна стоять между буквами совпадения, а не на его краю.
  // «∗» (U+2217) — звёздочка из маски (бл.ть → бл∗ть): для неё правила строже, чем для «*», набранной руками.
  // После маски вместо «б» — только настоящее продолжение (е.ать, е..ть; е-книга, ё.такой, е-мое — не мат)
  const EB_NEXT = '(?:‹(?<![∗])(?<![∗][бb6])[аеиіоуыюялнтьъкцшaeiouyjlntkc*@]›' +
    '|‹(?<=[∗][бb6])(?:ал|ат|ан|ок|ис|ну|уч|ыв|ен|ищ|ут|у$|и$)›|‹(?<=(?:лб|зг|lb|zg)[оo0][∗][бb6])$›' +
    '|‹(?<=[^∗][∗])(?:ать|ал|ан|аш|ут|ет|ло$|ла$|лан|ля$|ись|ну|уч|ок|ищ|ыр|у$|и$)›|‹(?<=[∗][∗])(?:ть|ло$|ла$|ну|ал)›' +
    '|‹(?<![∗])[0-9](?=[0-9]*[a-zа-яі@$*])›|‹(?<!^[еeё*]+6)(?<![∗])(?<![∗][бb6])$›)';
  const DEFS = {
    hui: {
      pre: 'на|по|ни|не|за|вы|о|а|от|до|раз|рас|пере|про|при|недо|под|об|с',
      // в-/у- — только перед «хуяр/хуяч» (вхуярил, ухуячил): иначе с-у-хую, у**ище;
      // после звёздочки корень берёт ещё букву: «ху#ня», «оху.ть» (маска внутри совпадения, а не на краю);
      // маска вместо «у» не продолжается «и» (них.изи, ох#їду)
      root: 'ху‹(?!(?<=[∗])[иіi1uy])›(?:й|е|ю|я)‹(?!(?<=[∗][еeё])(?!ть|л|нн|сос|та|т$|в|ш))›' +
        '(?:‹(?<=[*∗])(?:н[яеиюу]|л[оаиу]|т[ьаеуы]|сос|в[оаы])›)?|ху¡(?:ли|ле)$|(?:в|у)ху(?:яр|яч)',
      strong: '(?:на|ни|по)ху(?:й|я|ю)',
      // Ahuja, Hyun, Hyundai, Huel, feng shui, huuuu (растянутое «ху») — не мат
      lat: '(?:na|po|ni|ne|za|vy|vi|o|do|ot|pro|pri|pere|ras|raz|v|u)?(?:h|x|kh)(?:u(?:i|y|j)|y(?:i|u|j))' +
        '(?:a|e|u|o|ya|ja|yu|ju|na|nya|nja|nia|nyu|nju|niu|lo|la|li|ly|ta|to|t|ami|am|ah|ev.*|ov.*|sos.*' +
        '|ar.*|ach.*|ak.*|as.*|st.*|zm.*|tel.*)?$' +
        '|(?:na|po|ni|ne|za|vy|vi|o|do|ot|pro|pri|pere|ras|raz|v|u)?(?:h|x|kh)(?:u|y)(?:ya|ja|yu|ju|esos.*|eta|em|‹l›(?:i|e)|ev(?:y|yi|iy|a))$' +
        '|(?:o|a|po|za|pri|na|pro|vy|do|ras|raz)(?:h|x|kh)ue(?:t|l|v|n|s).*',
      latStrong: '(?:na|ni|po)(?:h|x|kh)u(?:i|y|j)$',
    },
    pizd: {
      pre: 'с|рас|раз|на|за|о|об|вы|до|при|по|от|у|из|ис|под|недо|пере|про|в',
      // манда — только целые слова и мандавошка, мандец: мандарин, мандат, мандала, команда, Аманда — не мат
      root: 'п¡(?:и|е|ы)(?:зд|з¡ж¡|с¡д¡)(?:‹(?<=[*∗])[аеиоуыюя]›)?|п¡з¡д¡' +
        '|манд(?:а|ы|е|у|ой|ою|ам|ами|ах)$|мандав(?:о|а)(?:ш|х)|мандец',
      strong: 'пизд',
      // пижама, пижон, чижик-пыжик — не мат; manda (исп. «посылает») — тоже
      lat: '(?:s|ras|raz|na|za|o|vy|vi|do|pri|po|ot|u|is|iz|pod|nedo|pere|pro|v)?(?:p(?:i|e|y)(?:zd|zj|sd)|pzd)|mandav(?:o|a)(?:sh|h)',
      latStrong: 'pizd',
    },
    eb: {
      pre: 'на|за|вы|у|до|по|про|при|пере|недо|долбо|долба|далбо|далба|раздолбо|мозго|зло|говно|свино|овце|дуро' +
        '|разъ|отъ|въ|съ|подъ|объ|изъ|взъ|насто|осто',
      // Ебург, ебонит, Ебенезер, Ебола, Ебро, ЕБРР, ЕБИТДА, е6 (шахматы), Е621 — не мат:
      // после «еб» нужна буква (цифра — только если за ней буква), и не любая
      // от-/раз- без ъ — только «отебись», «разебал»: «отебе» — это «о тебе» без пробела
      root: 'еб(?!онит|ург|енез|ол|итд)' + EB_NEXT + '|‹[йyj]+›об|‹й+›еба|от‹[её]+›б(?:и|а|у(?!рг))|раз‹[её]+›б(?:а|и|у(?!рг))' +
        '|‹[иі]+(?:ба(?:ть|ти|л(?:а|и|о)?$|в$|ш(?:и|у|ь)|н(?:ут|ат|ашк|ый|ий|ая|ое|ые|ого|ым|ько))|бись|бу(?:т|ч)?$|па(?:ть|л(?:а|и|о)?)$|пись$|бок$)›' +
        '|‹[еиі]+пок$›',
      strong: 'д(?:о|а)лб(?:о|а)еб',
      // ebay, ebony, ebook, Ebisu, ébano, Ebla, Doebler, Sebastian, Sebald, yob/yobbo, Jobs — не мат
      lat: '(?:na|za|vy|vi|u|do|po|pro|pri|pere|nedo|dolbo|dolba|mozgo|zlo|ot|raz|ras|ob)(?:y|j)?eb(?:[auinoysc]|en(?!e)|l(?!e)|$)' +
        '|(?:dolbo|dolba|mozgo)(?:y|j|i)?(?:e|o)b$' +
        '|(?:y|j)?eb(?:at|al|an(?!o$|os$)|ash|lo|lan|li|lya|lja|lia|uch|ut|nu|os|ite$|tvo)|(?:y|j)?eb(?:u|i)$' +
        '|(?:y|j)ob(?:a$|an|nu)|s(?:y|j)?eb(?:at|al(?!d)|is$)',
    },
    blya: {
      pre: 'вы|на|по|за|до|раз',
      // бляха, бляху, бляхою, Бляхман, бляшка, блямба, блямкать, бляклий (укр.), Блэтчли, блеять — обычные слова
      // «блет» — не с цифры: «6лет», «61лет» — это годы
      root: 'бля(?!х(?:а|и|е|у|ой|ою|ам|ами|ах|ман)(?!й|е|ю|я)|ш|м|кл|кн)(?:‹[тдtd]›|‹(?<![∗][я@r9*∗]|[∗]ya|[∗]ja|[∗]ia)›)|блэ(?:т(?!ч)|д)' +
        '|‹(?![0-9])›бл(?!ее)е(?:а)?т(?:ь)?$|бли(?:а|я)(?:т|д)|бль(?:а|я)(?:т|д)|пля(?:ть|дь|т|д)$',
      lat: '(?:vy|na|po|za|do|raz)?bl(?:ya|ja|ia|9)(?!h|sh|m)(?:‹[td]›)?|bl(?:e|i)(?:y|j)at',
    },
    mudak: {
      pre: 'за|об|раз',
      // мудрый, «нет муда» / «не в муде» (mood), МУДА (ДжоДжо), МУДО, Мудис, Муданьцзян — нет
      root: 'муда(?:к|ч|цк)|мудил|мудозвон|мудох|муден(?:ь|я|ю|ем|и|ей)$|мудя(?:м|ми|х)$' +
        '|обмуд(?:ок|ка|ку|ки|ков|ком|кам|ками)$',
      strong: 'мудак|мудил',          // «всемудача» (всем удача) — не мат
      lat: '(?:za|ob)?mud(?:ak|ach|il|ozvon)',
    },
    pidor: {
      pre: 'рас|раз|от|вы',
      // «пидоr» — латинская r как р; «пидр» — только с русской «и»: укр. підряд, підручник, підрахунок (під + р) — не мат;
      // ПИД-регулятор, Пидерсен, педикюр — тоже
      root: 'пид(?:о|а|е)‹(?:[рpr*])+›(?!сен)|п‹(?:[иu1*])+›др(?!ег)|педрил|педик(?:и|а|у|ом|ов|ами|ах)?$',
      strong: 'пидор|(?<!ски|ла)пидар',     // скипидар, лапидарный — нет
      lat: '(?:ras|raz|ot|vy)?pid(?:o|a|e)?r|pedril|pedik(?:i|a|u)?$',
    },
    gandon: { root: 'г(?:а|о)ндон', lat: 'g(?:a|o)ndon' },     // Гандан — нет
    zalupa: { root: 'залуп', lat: 'zalup' },
    suka: {
      // только целые слова: сук, сукно, суккулент, барсук, сучки, сучья, сучёные нитки — не трогаем
      root: 'сук(?:а|и|е|у|ой|ою|ам|ами|ах)$|сукабл|сукин(?:а|ы|у|ой|ого|ому|ым|ом|ых)?$' +
        '|сучк(?:а|ой|ою|у|е|ам|ами)$|сучек$|сучар(?:а|ы|е|у|ой|ами|ам|ах)?$|сучий$|суч(?:о|е)н(?:о|к)|су‹[кk]›о$|сцук(?:а|о|и|е|у)$',     // Сукко (посёлок) — нет
      strong: 'сукабл',
      lat: '(?:s|c)(?:u|y)k(?:a|in.*)$|cyk(?:i|e|u)$|(?:s|c)(?:u|y)kabl' +
        '|(?:s|c)(?:u|y)(?:ch|4)(?:ka|ku|ke|koi|koy|oi|ara|ary|are|aru|iy|ii|ij|onok|enok)$|(?:s|c)(?:u|y)ko$',
      latStrong: '(?:s|c)(?:u|y)kabl',
    },
    slurs: {
      root: 'нигг(?:е|а)р|нигер(?:ы|ов|ам|ами|ах|ом|у|ша|ше|шу)?$|нигга(?:с|з)?$|черномаз|черножоп' +
        '|жид(?:ы|ов|ам|ами|ах|а|у|ом|яра|яры|овка|овки|овку|овок|овский|овская|овское|овские|овня)?$' +
        '|хач(?:и|ей|ье|ам|ами|ах|ик|ики|ика|ику|иком|иков|иками|иха|ихи|иху)?$',
      lat: 'n(?:i|e|l)(?:g|q|9|6|b)(?:g|q|9|6|b)(?:er|a|ah|uh|az|as|ers|ahs|erz|uz)$|fag(?:s|got|gots|ot|ots|gy)?$' +
        '|f(?:a|@|4)(?:gg|66|99|qq)(?:ot|ots|et|ets|it|its|y)$|tran(?:ny|nies)$',
    },
    shluha: { root: 'шлюх|шлюш|шалав', lat: 'shl(?:y|j)?uh|shalav' },
    govno: {
      pre: 'на|за|обо|об|вы|у|по|от|про|пере|под|до|рас|из|в|ис',
      // сразу, сравнить, сражение, срам, сработать, отсрачивать — нет
      root: 'г(?:о|а)в¡н|дерьм|с¡р¡а(?:т|л|н|к)|с¡р¡ач(?!ив)|с¡р¡(?:у|ет|ут|ешь|ете|ем)(?:сь|ся)?$',
      lat: 'g(?:o|a)vn',
    },
    english: {
      lat: '(?:mother|motha|mutha|muther)?f(?:uck|uk|uq|ck)(?:s|ed|er|ers|ing|in|ings|face|head|wit|tard|off|up|boy|y|en)?$' +
        '|(?:bull|dip|horse|holy)?sh(?!iite)it(?:s|ty|tier|tiest|head|heads|hole|post|posting|ter|ted|ting|show|load|face|e|y)?$' +
        '|bitch(?:es|y|ing|ed|ass)?$|cunt(?:s|y|ish)?$|ashole(?:s)?$|whore(?:s|house)?$|slut(?:s|ty)?$',
    },
  };

  const MS = '∗';           // звёздочка из маски (см. выше)
  const STAR = /[*∗]/;

  // Похожие символы: латиница, цифры, знаки. Первая строка — одиночные символы, дальше — сочетания;
  // { re } — кусок RegExp (цифра 6 — это «б», только если дальше буква: е6 в шахматах и Е621 — не мат).
  const SIX = { re: '6(?=[0-9]*[a-zа-яі@$*∗]|$)' };
  const CYR = {
    а: ['аa@4'], б: ['бb', SIX], в: ['вbv8'], г: ['гgr'], д: ['дd'], е: ['еeё'], ж: ['ж', 'zh'], з: ['зz3'],
    и: ['иuіi1'], й: ['йиuiіyj1'], к: ['кk'], л: ['лl1'], м: ['мm'], н: ['нhn'], о: ['оo0'], п: ['пpn'],
    р: ['рp'], с: ['сc$s'], т: ['тt'], у: ['уyu'], ф: ['фf'], х: ['хxh', 'kh', '}{'], ц: ['цc', 'ts'],
    ч: ['ч4', 'ch'], ш: ['шw', 'sh'], щ: ['щ', 'sch', 'sh'], ъ: ["ъь'’`"], ы: ['ы'], ь: ['ьъ'], э: ['эe'],
    ю: ['ю', 'yu', 'ju', 'iu'], я: ['я@r9', 'ya', 'ja', 'ia'],
  };
  const LAT = { a: ['a@4'], b: ['b', SIX], e: ['e3'], i: ['i1'], l: ['l1'], o: ['o0'], s: ['s$5'], z: ['z3'] };

  const escRe = s => s.replace(/[\\^$.*+?()[\]{}|/]/g, '\\$&');
  const escCls = s => s.replace(/[\\\]\[^-]/g, '\\$&');

  function look(ch, table) {
    if (table[ch]) return table[ch];
    return /[a-zа-я]/.test(ch) ? [ch] : null;
  }

  // Буква → (?:[похожие*∗]|сочетания)+ ; внутри (?! … ) и (?<! … ) — без звёздочек, чтобы исключения на них не срабатывали.
  // Поэтому в шаблонах после буквы не ставить ?, * или {n} — только после скобки: (?:г)?
  function expand(src, table) {
    let out = '';
    let br = false;
    const stack = [];
    const neg = () => stack.length > 0 && stack[stack.length - 1];
    for (let i = 0; i < src.length; i++) {
      const ch = src[i];
      if (ch === '‹') { const j = src.indexOf('›', i); out += src.slice(i + 1, j); i = j; continue; }
      const L = look(ch, table);
      if (br) {
        if (ch === ']') br = false;
        out += L ? escCls(L[0]) + (neg() ? '' : '*∗') : ch;
        continue;
      }
      if (ch === '[') { br = true; out += ch; continue; }
      if (ch === '(') { stack.push(src.startsWith('(?!', i) || src.startsWith('(?<!', i) || neg()); out += ch; continue; }
      if (ch === ')') { stack.pop(); out += ch; continue; }
      if (!L) { out += ch; continue; }
      const noMask = src[i + 1] === '¡';
      if (noMask) i++;
      const alts = ['[' + escCls(L[0]) + (neg() ? '' : noMask ? '*' : '*∗') + ']']
        .concat(L.slice(1).map(x => (typeof x === 'string' ? escRe(x) : x.re)));
      out += '(?:' + alts.join('|') + ')+';
    }
    return out;
  }

  // cap — приставки в отдельной скобке (для выбора группы у слов со звёздочками)
  function groupSource(def, script, cap) {
    if (script === 'lat') return def.lat ? expand(def.lat, LAT) : null;
    if (!def.root) return null;
    const root = '(?:' + expand(def.root, CYR) + ')';
    const pre = def.pre ? '(?:' + def.pre.split('|').map(p => expand(p, CYR)).join('|') + '){0,2}' : '';
    return cap ? '(' + pre + ')' + root : pre + root;
  }

  // Готовые куски RegExp по группам (строятся один раз при загрузке)
  const SOURCES = {};
  const EACH = {};     // по одной группе — для слов со звёздочками
  for (const g of CENSOR_GROUPS) {
    const d = DEFS[g.id];
    const s = SOURCES[g.id] = {
      cyr: groupSource(d, 'cyr'), lat: groupSource(d, 'lat'),
      strongCyr: d.strong ? expand(d.strong, CYR) : null, strongLat: d.latStrong ? expand(d.latStrong, LAT) : null,
    };
    EACH[g.id] = { cyr: s.cyr && new RegExp('^(?:' + groupSource(d, 'cyr', true) + ')'), lat: s.lat && new RegExp('^(?:' + s.lat + ')') };
  }

  // ---------------------------------------------------------------- нормализация текста
  // Невидимые символы (\p{Cf}: U+200B–U+200F, U+202A–U+202E, U+2060–U+2064, теги…) и «пустые» буквы
  // (U+115F, U+1160, U+3164, U+FFA0) выбрасываем; комбинируемые знаки (\p{M}: зачёркивание, подчёркивание,
  // zalgo, ударения, U+034F, U+17B4, U+180B–U+180D, вариации U+FE00–U+FE0F) — тоже.
  // NFKC складывает полноширинные, «математические», обведённые буквы; дальше — таблица похожих букв.
  const INVIS = /^[\p{Cf}\u115f\u1160\u3164\uffa0]/u;
  const MARKS = /\p{M}+/gu;
  const CLUSTER = /[\s\S]\p{M}*/gu;
  // Текст, в котором нечего нормализовать (быстрый путь)
  const NEEDS = /[^\t\n\r\x20-\x7e\xa0\xab\xbb\xb7\u0401\u0410-\u044f\u0451\u2013\u2014\u2018\u2019\u201c\u201d\u2022\u2026\u2116\u{1F300}-\u{1F64F}\u{1F680}-\u{1F6FF}\u{1F900}-\u{1F9FF}\u{1FA70}-\u{1FAFF}]/u;
  const HOMO = {
    // греческие
    α: 'a', β: 'b', γ: 'y', δ: 'б', ε: 'e', ζ: 'z', η: 'n', ι: 'i', κ: 'k', λ: 'л', μ: 'm', ν: 'v', ο: 'o', π: 'п',
    ρ: 'p', σ: 'o', ς: 'c', ϲ: 'c', τ: 't', υ: 'y', φ: 'ф', χ: 'x', ω: 'w', ϰ: 'k', ϱ: 'p',
    // кириллица других языков (ї, ў, ӯ, ё… раскладываются сами: NFD + без знаков)
    ҳ: 'х', ӽ: 'х', ӿ: 'х', ү: 'у', ұ: 'у', ѕ: 's', қ: 'к', ҝ: 'к', ҟ: 'к', ҡ: 'к', ј: 'j', һ: 'h', ӏ: 'l',
    ө: 'о', ѳ: 'о', ԁ: 'd', є: 'е', ґ: 'г', ғ: 'г', ҕ: 'г', ӻ: 'г', ҙ: 'з', ҫ: 'с', ң: 'н', ҥ: 'н', ӈ: 'н',
    ӊ: 'н', ҷ: 'ч', ҹ: 'ч', ӌ: 'ч', ә: 'е', ҽ: 'е', ҿ: 'е', ѡ: 'w', ԝ: 'w', ԛ: 'q', ҏ: 'р', ҍ: 'ь', ѵ: 'v',
    // латиница без разложения
    ı: 'i', ł: 'l', ø: 'o', đ: 'd', ħ: 'h', ŧ: 't', ƒ: 'f', ɑ: 'a', ɡ: 'g', ȷ: 'j',
    // капитель
    ᴀ: 'a', ʙ: 'b', ᴄ: 'c', ᴅ: 'd', ᴇ: 'e', ꜰ: 'f', ɢ: 'g', ʜ: 'h', ɪ: 'i', ᴊ: 'j', ᴋ: 'k', ʟ: 'l', ᴍ: 'm', ɴ: 'n',
    ᴏ: 'o', ᴘ: 'p', ʀ: 'r', ꜱ: 's', ᴛ: 't', ᴜ: 'u', ᴠ: 'v', ᴡ: 'w', ʏ: 'y', ᴢ: 'z', ᴦ: 'г', ᴧ: 'л', ᴨ: 'п', ᴩ: 'р',
    '¥': 'y', '\u2800': ' ',
  };
  const foldCache = new Map();

  // Один символ со знаками → нормализованная строка (может быть пустой или длиннее)
  function fold(cl) {
    let f = foldCache.get(cl);
    if (f !== undefined) return f;
    f = '';
    if (!INVIS.test(cl)) {
      for (const ch of cl.normalize('NFC').normalize('NFKC')) {
        const lo = ch.toLowerCase();
        if (lo === 'й' || (lo.length === 1 && lo >= 'а' && lo <= 'я')) { f += lo; continue; }
        for (const y of lo.normalize('NFD').replace(MARKS, '')) f += HOMO[y] || y;
      }
    }
    if (foldCache.size > 5000) foldCache.clear();
    foldCache.set(cl, f);
    return f;
  }

  // Текст → { low, st, en }: нижний регистр, ё → е, без невидимых и знаков, похожие буквы сложены.
  // st[i]/en[i] — где в исходном тексте символ low[i] (null — позиции совпадают)
  function prep(text) {
    if (!NEEDS.test(text)) {
      const l = text.toLowerCase();
      return { low: l.indexOf('ё') < 0 ? l : l.replace(/ё/g, 'е'), st: null, en: null };
    }
    let low = '';
    const st = [], en = [];
    CLUSTER.lastIndex = 0;
    let m;
    while ((m = CLUSTER.exec(text))) {
      const f = fold(m[0]);
      if (!f) continue;
      const s = m.index, e = s + m[0].length;
      for (let k = 0; k < f.length; k++) { st.push(s); en.push(e); }
      low += f;
    }
    return { low, st, en };
  }
  const normText = s => prep(String(s == null ? '' : s)).low;

  // ---------------------------------------------------------------- разбор текста
  // Внутри слова: буквы (и похожие знаки @ $ * }{), мягкие разделители (х.у.й, х-у-й, х_у_й — склеиваем),
  // жёсткие — знаки препинания конца фразы (, ; ! ? … ...): «Бляха,я забыл», «ох,уйду» — это два слова,
  // склеиваем, только если все куски — одиночные буквы (х,у,й); эмодзи между буквами (х🔥у🔥й).
  // Апостроф (х'у'й — разделитель между одиночными буквами, от'ебись, об'єкт — буква «ъ» внутри слова)
  const K_LETTER = 0, K_SOFT = 1, K_HARD = 2, K_EMO = 3, K_APOS = 4;
  const APOS = "'’‘`´ʼ";
  const LETTERISH = /[\p{L}\p{N}*@${}]/u;
  const SOFT_RE = /[\p{P}+=^`´|~<>−∙°′″]/u;
  const HARD_CH = ',;!?…';
  const MASK_CH = '.#%_-?!~';          // маска вместо буквы: бл.ть, х#й, п!дор, бл?ть
  const NOT_LETTER = /[^\p{L}\p{N}*@${}]/u;
  function kindOf(ch) {
    const c = ch.charCodeAt(0);
    if ((c >= 97 && c <= 122) || (c >= 0x430 && c <= 0x44f) || (c >= 48 && c <= 57)) return K_LETTER;
    if (LETTERISH.test(ch)) return K_LETTER;
    if (HARD_CH.indexOf(ch) >= 0) return K_HARD;
    if (APOS.indexOf(ch) >= 0) return K_APOS;
    return SOFT_RE.test(ch) ? K_SOFT : K_EMO;
  }
  const LEAD = /^(?:(?!\}\{)[^\p{L}\p{N}@$])+/u;       // пунктуация перед словом («}{уй» — это х)
  const TRAIL = /[^\p{L}\p{N}@$*]+$/u;                 // после слова (звёздочки оставляем: «бля*»)
  const CHUNK = /\S+/g;
  const HAS_CYR = /[а-я]/;
  const HAS_LAT = /[a-z]/;
  const VOWEL = /^[аеиоуыэюяіaeiouy]$/;
  const ONE_LETTER = new Set(['а', 'и', 'о', 'у', 'я', 'в', 'к', 'с', 'ж', 'б', 'a', 'i']);
  // Два обычных слова через точку, дефис, «/» или «..» — склейка, а не маска и не одно слово:
  // «за-бан», «у.бан», «её.блин», «её.ок», «ох..не», «ах..я», «её/был» («ее» + «б…» — не «еб»)
  const GLUE_LEFT = new Set(('за до на по от из со во ко об не ни но да ну то же её ее он мы вы ты их им ей ох ах эх ух ой ай эй ' +
    'ага всё все это там тут вот как так уже ещё еще про при под над для без').split(' '));
  const GLUE_RIGHT = new Set(('бан баны бана бану баном блин ок окей не нет но ну да на я вы мы ты он она оно они и а её ее его ' +
    'ему ей им их бы был была были было без ни во по за до от из со то же вот там тут').split(' '));
  const twoWords = (a, b) => a === 'ее' ||
    ((a.length > 1 || b.length > 1) && GLUE_RIGHT.has(b) && (ONE_LETTER.has(a) || GLUE_LEFT.has(a)));
  const RUN_MULTI = new Set(['}{', 'kh', 'sh', 'ch', 'zh', 'ts', 'ya', 'ja', 'ia', 'yu', 'ju', 'iu']);
  const WORD_CH = /[\p{L}\p{N}*]/u;
  const REPEAT3 = /(.)\1\1+/g;
  const TRAIL_DIG = /[0-9]+$/;
  const LEAD_GLUE = /^(?:@?[a-z0-9_]+)(?=[а-я])/;
  // Латинское слово + дефис + русское окончание (Shure-ом, Hue-шка, Job-ом) — судим только по латинице
  const LAT_CYR_END = /^([a-z][a-z0-9]+)['’\-]([а-я]{1,7})$/;
  // «Нигер», «Нигеру» (страна, река), «Хачик» (армянское имя) с заглавной буквы — имена, не оскорбления
  const PROPER = /^(?:н[иі]гер(?!г)|хачик)/;

  // Ссылка в слове (https://сайт.com…, www.сайт.ru…, youtu.be/…, t.me/…, site.com/…) → с какой позиции она начинается, иначе -1.
  // В ссылках не ищем ни мат, ни слова замен: «…?t=3600s», «youtube.com/VS» — не трогаем.
  // Нужен адрес сайта с доменом (.com, .рф): «https://хуй», «www.хуй» — не ссылки
  const URL_RE = /(?:(?:https?|ftp):\/\/(?:www\.)?|www\.)[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)*\.(?:[a-z]{2,12}|рф)(?![\p{L}\p{N}-])|[a-z0-9][a-z0-9-]{0,62}(?:\.[a-z0-9-]{1,63}){0,4}\.(?:[a-z]{2,12}|рф)(?::[0-9]{1,5})?\//iu;
  function urlAt(w) {
    if (w.indexOf('/') < 0 && !/www\./i.test(w)) return -1;
    const m = URL_RE.exec(w);
    return m ? m.index : -1;
  }

  // Нижний регистр той же длины (чтобы позиции совпадали с исходным текстом), ё → е
  function lower(s) {
    let l = s.toLowerCase();
    if (l.length !== s.length) {
      l = '';
      for (const ch of s) { const x = ch.toLowerCase(); l += x.length === ch.length ? x : ch; }
    }
    return l.indexOf('ё') < 0 ? l : l.replace(/ё/g, 'е');
  }

  // «*» — буква, но не первая; настоящих букв не меньше двух и не меньше, чем звёздочек
  function starsOk(s) {
    let stars = 0;
    for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c === 42 || c === 0x2217) stars++; }
    if (!stars) return true;
    return s[0] !== '*' && s[0] !== MS && s.length - stars >= 2 && s.length - stars >= stars;
  }

  function which(m, from) {
    for (let i = from; i < m.length; i++) if (m[i] !== undefined) return i - from;
    return -1;
  }

  // Слово без разделителей → { g: id группы | 'extra', x: номер своего слова, len: длина совпадения } или null
  function matchWord(w, C) {
    if (w.length < 2 || w[0] === '*' || w[0] === MS || C.white.has(w)) return null;
    const cyr = HAS_CYR.test(w), lat = HAS_LAT.test(w);
    if (!cyr && !lat) return null;
    if (!starsOk(w)) return null;
    // «хууууууй» → «хууй», и не длиннее 64: шаблоны привязаны к началу слова, а так нет долгих переборов
    if (w.length > 3) w = w.replace(REPEAT3, '$1$1');
    if (w.length > 64) w = w.slice(0, 64);
    let m, r;
    if (C.extraOne.length && (r = extraWord(w, C))) return r;
    // Со звёздочками слово неоднозначно (п*дор — и «пзд», и «пидор»): берём группу с самым длинным совпадением
    if (STAR.test(w)) {
      if (cyr && (r = bestOf(w, C.on, 'cyr', lat))) return r;
      return lat ? bestOf(w, C.on, 'lat', false) : null;
    }
    if (cyr && C.cyrRe && (m = C.cyrRe.exec(w)) && mixOk(w, m, lat) && numOk(w, m[0])) {
      const g = C.cyrIds[which(m, 1)];
      if (!lat || !preOnly(w, m, g)) return { g, len: m[0].length };
      // русская приставка + латинский корень («отEbay», «доHyundai», «наhui») — судим латинское слово
      const t = w.replace(/^[а-я]+/, '');
      return t.length >= 2 ? matchWord(t, C) : null;
    }
    if (lat && C.latRe && (m = C.latRe.exec(w)) && numOk(w, m[0])) return { g: C.latIds[which(m, 1)], len: m[0].length };
    return null;
  }

  // Сколько в строке не цифр (буквы, @, $, звёздочки)
  function lettersIn(s) {
    let n = 0;
    for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c < 48 || c > 57) n++; }
    return n;
  }
  // Слово с цифры: число + единица («619р» → б-л-я…, «6199руб», «xbox 360s», «…?t=3600s») — не мат,
  // если в совпадении меньше двух не цифр; «6лять», «3аебал», «п1дор», «е6@ть», «х*й» — мат
  const numOk = (w, s, min) => !(w.charCodeAt(0) >= 48 && w.charCodeAt(0) <= 57) || lettersIn(s) >= (min === undefined ? 2 : min);

  // Смесь алфавитов (xуй, pizdец, e6aть): кириллический шаблон засчитываем, только если рядом с совпадением
  // есть кириллица — иначе «Hyundai-овский», «Ebayа» превратились бы в мат (цифры и @ латиницей не считаем)
  function mixOk(w, m, lat) {
    if (!lat) return true;
    let end = m[0].length + 1;
    for (let i = 0; i < m[0].length; i++) if (!/[a-zа-я]/.test(m[0][i])) end++;
    return HAS_CYR.test(w.slice(0, end));
  }

  // Кириллица только в приставке, а корень целиком латиницей: это русский предлог, приклеенный к латинскому слову
  function preOnly(w, m, g) {
    const c = /^[а-я]*/.exec(w)[0].length;
    if (!c || HAS_CYR.test(w.slice(c))) return false;       // слово = русское начало + латинский хвост
    const pm = EACH[g].cyr.exec(w);
    return !!pm && c <= (pm[1] ? pm[1].length : 0);
  }

  // при равной длине — где меньше букв ушло на приставки (с**ий — «сучий», а не «с-хуй»)
  function bestOf(w, ids, script, lat) {
    let best = null, len = 0, pre = 0, m;
    for (const id of ids) {
      const re = EACH[id][script];
      if (!re || !(m = re.exec(w)) || (script === 'cyr' && !mixOk(w, m, lat)) || !numOk(w, m[0])) continue;
      const p = m[1] ? m[1].length : 0;
      if (m[0].length > len || (m[0].length === len && p < pre)) { best = id; len = m[0].length; pre = p; }
    }
    return best ? { g: best, len } : null;
  }

  // Слово целиком: как обычно, потом «сука1», «2хуя», «LULхуй», «@streamerхуй», «идинахуй», «нупиздец».
  // off — сколько букв в начале слова не мат (их не прячем)
  function matchFull(w, C) {
    if (w.length < 2 || C.white.has(w)) return null;
    let r = matchWord(w, C), m;
    if (r || STAR.test(w)) return r;
    if ((m = TRAIL_DIG.exec(w)) && m.index >= 3 && (r = matchWord(w.slice(0, m.index), C))) return r;
    if ((m = LEAD_GLUE.exec(w)) && w.length - m[0].length >= 2 && (r = matchWord(w.slice(m[0].length), C))) {
      return { g: r.g, x: r.x, len: r.len, off: m[0].length };
    }
    if (w.length >= 5 && (C.strongCyr || C.strongLat)) {
      const s = w.length > 64 ? w.slice(0, 64) : w;
      if (HAS_CYR.test(s)) {
        // корень — русскими буквами: «awpезда», «doomудача», «венаhyundai» — это латинское слово + «езда», «удача»
        if (C.strongCyr && (m = C.strongCyr.exec(s)) && cyrCount(m[0]) >= 2 && HAS_CYR.test(m[0][0]) && !HAS_LAT.test(m[0])) return { g: C.strongCyrIds[which(m, 1)], len: m[0].length, off: m.index };
      } else if (C.strongLat && (m = C.strongLat.exec(s)) && numOk(m[0], m[0])) return { g: C.strongLatIds[which(m, 1)], len: m[0].length, off: m.index };
    }
    return null;
  }
  // «Одна буква» в разрядке: буква, повторённая буква (яяя) или сочетание-подобие (}{, ya, }{}{)
  function letterUnit(c) {
    const n = c.length;
    if (n <= 6 && c === c[0].repeat(n)) return kindOf(c[0]) === K_LETTER;
    return n <= 10 && n % 2 === 0 && RUN_MULTI.has(c.slice(0, 2)) && c === c.slice(0, 2).repeat(n / 2);
  }
  // Где в слове w последняя буква совпадения длиной len (matchWord схлопывает повторы: «хууууй» → «хууй»)
  function lastIdx(w, len) {
    if (w.length <= 3) return len - 1;
    let k = 0;
    for (let i = 0; i < w.length; i++) {
      if (i >= 2 && w[i] === w[i - 1] && w[i] === w[i - 2]) continue;
      if (++k === len) return i;
    }
    return w.length - 1;
  }
  function cyrCount(s) {
    let n = 0;
    for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c >= 0x430 && c <= 0x44f) n++; }
    return n;
  }

  // ---------------------------------------------------------------- свои слова (без RegExp)
  // Своё слово → последовательность «букв»: { one: похожие одиночные символы, multi: сочетания, min: сколько раз подряд }.
  // Повторы схлопываются так же, как во входном тексте, одинаковые соседние буквы сливаются (нееееет → н,е×2,т),
  // а совпадение ищется автоматом за линейное время — никакое слово не заставит RegExp перебирать варианты часами.
  function unitOf(ch) {
    const L = /[а-я]/.test(ch) ? look(ch, CYR) : /[a-z]/.test(ch) ? look(ch, LAT) : null;
    if (!L) return ch.length === 1 ? { one: ch, multi: [] } : { one: '', multi: [ch] };
    const one = L[0] + '*' + MS + (L.indexOf(SIX) >= 0 ? '6' : '');
    return { one, multi: L.slice(1).filter(x => typeof x === 'string') };
  }
  function unitsOf(word, sep) {
    const out = [];
    const parts = sep ? word.split(' ') : [word];
    parts.forEach((p, k) => {
      if (k) out.push({ one: '', multi: [], sep: true, min: 1 });
      let prevKey = null;
      for (const ch of p.replace(REPEAT3, '$1$1')) {
        const u = unitOf(ch);
        const key = u.one + '|' + u.multi.join('|');
        if (key === prevKey) { out[out.length - 1].min++; continue; }
        u.min = 1;
        out.push(u);
        prevKey = key;
      }
    });
    let n = 0;
    for (const u of out) { u.id = n; n += u.min; }
    return { units: out, n };
  }
  const PHRASE_SEP = /[\s.,!?;:\-_~"'«»()]/;
  // Своя фраза: самое левое (при равенстве — самое длинное) совпадение в s с позиции from: { s, e } или null.
  // startOk(i) — можно ли начать с позиции i. Автомат идёт по тексту один раз: состояние — «единица j, повторов c»,
  // для каждого помним самое раннее начало; куски длиннее буквы (kh, sch) кладём на позицию вперёд (кольцо из 8).
  function unitsFind(P, s, from, startOk) {
    const U = P.units, K = U.length, n = s.length, N = P.n;
    if (!P.sj) {
      P.sj = new Int32Array(N); P.sc = new Int32Array(N);
      U.forEach((u, j) => { for (let c = 1; c <= u.min; c++) { P.sj[u.id + c - 1] = j; P.sc[u.id + c - 1] = c; } });
    }
    const start = new Int32Array(8 * N).fill(-1);   // [слот кольца * N + состояние] → самое раннее начало
    const list = new Int32Array(8 * N);             // состояния, ждущие в слоте
    const cnt = new Int32Array(8);
    let best = -1, bestEnd = -1, pending = 0;
    // состояние id с началом st — на позицию pos; единица u с позиции i — дальше по всем подходящим кускам
    const put = (pos, id, st) => {
      const r = pos & 7, k = r * N + id;
      if (start[k] < 0) { start[k] = st; list[r * N + cnt[r]++] = id; pending++; } else if (st < start[k]) start[k] = st;
    };
    const step = (u, i, id, st) => {
      const ch = s[i];
      if (u.sep) { if (PHRASE_SEP.test(ch)) put(i + 1, id, st); return; }
      if (u.one.indexOf(ch) >= 0) put(i + 1, id, st);
      const m = u.multi;
      for (let k = 0; k < m.length; k++) if (s.startsWith(m[k], i)) put(i + m[k].length, id, st);
    };
    for (let i = from; i <= n; i++) {
      const r = i & 7, c0 = cnt[r];
      if (c0) {
        cnt[r] = 0;
        pending -= c0;
        for (let q = 0; q < c0; q++) {
          const id = list[r * N + q], k = r * N + id, st = start[k];
          start[k] = -1;
          const j = P.sj[id], c = P.sc[id], u = U[j];
          if (j === K - 1 && c >= u.min && (best < 0 || st < best || (st === best && i > bestEnd))) { best = st; bestEnd = i; }
          if (i === n || (best >= 0 && st > best)) continue;
          step(u, i, u.id + (c < u.min ? c : u.min - 1), st);
          if (c >= u.min && j + 1 < K) step(U[j + 1], i, U[j + 1].id, st);
        }
      }
      if (i === n || (best >= 0 && !pending)) break;
      if (best < 0 && startOk(i)) step(U[0], i, 0, i);
    }
    return best >= 0 ? { s: best, e: bestEnd } : null;
  }
  // Одно своё слово — с начала слова w: длина самого длинного совпадения или -1 (тот же автомат, без Map)
  function unitsPrefix(P, w) {
    const U = P.units, K = U.length, n = w.length;
    const at = [];                     // позиция → состояния (единица << 8 | сколько раз подряд)
    let best = -1, far = 0;
    const add = (pos, st) => {
      const a = at[pos];
      if (!a) at[pos] = [st];
      else if (a.indexOf(st) < 0) a.push(st);
      if (pos > far) far = pos;
    };
    const go = (u, i, st) => {
      if (i >= n) return;
      if (u.one.indexOf(w[i]) >= 0) add(i + 1, st);
      for (let k = 0; k < u.multi.length; k++) if (w.startsWith(u.multi[k], i)) add(i + u.multi[k].length, st);
    };
    go(U[0], 0, 1);
    for (let i = 1; i <= far; i++) {
      const a = at[i];
      if (!a) continue;
      for (let q = 0; q < a.length; q++) {
        const st = a[q], j = st >> 8, c = st & 255, u = U[j];
        if (j === K - 1 && c >= u.min) best = i;
        go(u, i, (j << 8) | Math.min(c + 1, u.min));
        if (c >= u.min && j + 1 < K) go(U[j + 1], i, ((j + 1) << 8) | 1);
      }
    }
    return best;
  }
  function extraWord(w, C) {
    const list = C.extraFirst.get(w[0]);
    if (!list) return null;
    for (const x of list) {
      const P = C.extraOne[x];
      const e = unitsPrefix(P, w);
      if (e > 0 && numOk(w, w.slice(0, e), P.letters)) return { g: 'extra', x: P.idx, len: e };
    }
    return null;
  }

  // Ищет мат в строке. Возвращает [{ s, e, g, x, n }] — позиции в исходной строке, группа, длина слова без разделителей.
  function scan(text, C) {
    const hits = [];
    if (!text || !C.anyCensor) return hits;
    const P = prep(text);
    const low = P.low;
    const toks = [];
    CHUNK.lastIndex = 0;
    let m;
    while ((m = CHUNK.exec(low))) {
      // ссылку не трогаем, слово перед ней (приклеенное) — проверяем
      const u = urlAt(m[0]);
      if (u === 0) continue;
      const str = u > 0 ? m[0].slice(0, u) : m[0];
      const s = m.index, e = s + str.length;
      const lead = (LEAD.exec(str) || [''])[0].length;
      if (lead === str.length) { toks.push({ s, e, cs: e, ce: e, lead, trail: 0 }); continue; }
      let trail = (TRAIL.exec(str) || [''])[0].length;
      if (trail) { const k = str.lastIndexOf('}{'); if (k >= str.length - trail) trail = str.length - k - 2; }   // «}{» в конце — это х
      toks.push({ s, e, cs: s + lead, ce: e - trail, lead, trail });
    }
    const covered = C.phrases.length ? phraseHits(low, C, hits) : null;

    const push = (s, e, hit, n) => {
      if (covered && covered.some(r => s < r[1] && e > r[0])) return;
      hits.push({ s, e, g: hit.g, x: hit.x, n });
    };
    // исходный текст куска [s, e) нормализованной строки
    const orig = (s, e) => (P.st ? text.slice(P.st[s], P.en[e - 1]) : text.slice(s, e));
    const proper = (hit, w, s, e) => {
      // «ЕБ» заглавными — сокращение (ЕБ-1, ЕБ РФ), а не «ёб»
      if (hit.g === 'eb' && w.length === 2) { const o = orig(s, e); return o === o.toUpperCase(); }
      if (hit.g !== 'slurs' || !PROPER.test(w)) return false;
      const letters = orig(s, e).match(/\p{L}/gu) || [];
      return letters.length > 1 && letters[0] !== letters[0].toLowerCase() &&
        letters.slice(1).every(ch => ch === ch.toLowerCase()) && letters.slice(1).some(ch => ch !== ch.toUpperCase());
    };
    // найденное в склеенном слове w (ix[i] — позиция буквы w[i] в low) → в список
    const pushW = (hit, w, ix, e) => {
      const off = hit.off || 0;
      push(ix[off], e, hit, w.length - off);
    };

    // слово [cs, ce) без разделителей
    const plainWord = (cs, ce) => {
      const core = low.slice(cs, ce);
      const hit = matchFull(core, C);
      if (!hit) { const d = core.indexOf('$', 1); return d > 0 && d < core.length - 1 && maskTry([{ w: core, s: cs, e: ce }], []); }   // х$й
      if (proper(hit, core, cs, ce)) return false;
      push(cs + (hit.off || 0), ce, hit, core.length - (hit.off || 0));
      return true;
    };

    // Маска вместо буквы (бл.ть, х#й, п!дор, бл?ть, х$й, х..й): склеенное слово не нашлось — пробуем знак как букву.
    // Не засчитываем: если «!», «?», «..» стоят между двумя словами, а без знака слово — мат (это склейка
    // через конец фразы: «ох!уехал», «бляха!ещё»); если знак на краю совпадения (е-мое, ху-ху, Е-бург);
    // точку, дефис и подчёркивание — только между русскими кусками (e-mail, Hyun-woo, вы-by, до-Path — не маски).
    const maskTry = (pcs, seps, only) => {
      if (!seps.some(sp => sp.mask) && !pcs.some(p => p.w.indexOf('$', 1) > 0)) return false;
      // буквы по одной (а.х.е, б.л.т) — это разделители, а не маски;
      // две буквы: «х.й» — маска, а «Е.Б.», «е#б» — нет (без знака это уже «еб»)
      const ones = pcs.every(p => p.w.length === 1);
      if (ones && pcs.length > 2) return false;
      // маска — внутри короткого слова (бл.ть, за.упа, долбо.б): «до.уйдёт», «раз.езда», «ПИД-регулятор» — два слова
      let total = 0;
      for (const p of pcs) total += p.w.length;
      if (total > 8) return false;
      let plain = '', bang = '', star = '', stars = 0, bangs = 0, strict = ones, noStar = total > 6;
      const subs = [];          // где в слове знаки-маски
      const cyr = pcs.some(p => HAS_CYR.test(p.w));
      const wordy = p => p.w.length >= 2 || ONE_LETTER.has(p.w);
      pcs.forEach((p, k) => {
        if (k) {
          const sp = seps[k - 1], prev = pcs[k - 1];
          const a = prev.w.length, b = p.w.length;
          // по обе стороны — одна азбука (e#тема, вы-by — не маски)
          let ok = sp.mask && HAS_CYR.test(prev.w) === HAS_CYR.test(p.w);
          if (ok && sp.k === K_HARD) {
            // «!», «?», «..»: после слова из одной буквы (а!уехал) и между словами (ох!уехал, bro!на) — конец фразы
            // в латинице — только «!» как «i» (n!gga), без звёздочки (d!ebay)
            ok = HAS_CYR.test(prev.w) && (a === 1 ? !ONE_LETTER.has(prev.w) && !(VOWEL.test(prev.w) && /[!?]/.test(sp.str)) : a <= 2 && b <= 2);
          } else if (ok && !/^[#%~]+$/.test(sp.str)) {
            ok = HAS_CYR.test(prev.w);        // точка, дефис, подчёркивание — только в русских словах (e-mail, Hyun-woo)
          }
          if (ok && twoWords(prev.w, p.w)) ok = false;
          if (sp.mask && sp.k === K_HARD && wordy(prev) && wordy(p)) strict = true;
          // «!» вместо «и» (п!дор, ж!д, n!gga) — вариант осторожнее звёздочки, пробуем всегда
          const bangOk = sp.str === '!' && HAS_CYR.test(prev.w) === HAS_CYR.test(p.w) && !(a === 1 && VOWEL.test(prev.w));
          if (ok || bangOk) {
            for (let i = 0; i < sp.str.length; i++) {
              subs.push(star.length);
              star += MS; stars++;
              if (sp.str[i] === '!') { bang += cyr ? 'и' : 'i'; bangs++; } else bang += MS;
            }
            if (!ok) noStar = true;
          }
        }
        plain += p.w;
        for (let i = 0; i < p.w.length; i++) {
          const ch = p.w[i];
          if (ch === '$' && i > 0 && i < p.w.length - 1) { subs.push(star.length); star += MS; bang += MS; stars++; } else { star += ch; bang += ch; }
        }
      });
      if (!stars || (strict && matchWord(plain, C))) return false;
      const e = pcs[pcs.length - 1].e;
      const tries = [];
      if (bangs) tries.push(bang);
      if (!noStar) tries.push(star);
      for (const w of tries) {
        const hit = matchWord(w, C);
        if (!hit || (only && hit.g !== only)) continue;
        // знак должен стоять внутри совпадения, а не последней буквой (ху!лёня, е-книга — не маски)
        const end = lastIdx(w, hit.len);
        if (!subs.some(p => p <= end) || subs.indexOf(end) >= 0) continue;
        push(pcs[0].s, e, hit, w.length);
        return true;
      }
      return false;
    };

    // Слово с разделителями внутри: куски букв и разделители между ними
    const sepWord = (cs, ce) => {
      const core = low.slice(cs, ce);
      const lc = LAT_CYR_END.exec(core);
      if (lc) {
        const hit = matchFull(lc[1], C);
        if (hit) push(cs, ce, hit, lc[1].length);
        return !!hit;
      }
      const latin = !HAS_CYR.test(core);
      const parse = aposLetter => {
        const pcs = [], seps = [];
        let i = cs, cur = null, sp = null;
        while (i < ce) {
          const cp = low.codePointAt(i), len = cp > 0xffff ? 2 : 1;
          const ch = low.slice(i, i + len);
          let k = kindOf(ch);
          if (k === K_APOS) k = aposLetter ? K_LETTER : latin ? K_SOFT : K_EMO;
          if (k === K_LETTER) {
            if (sp) { if (pcs.length) seps.push(sp); sp = null; }     // разделители до первой буквы — не в счёт
            if (!cur) { cur = { w: '', s: i, e: i }; pcs.push(cur); }
            cur.w += ch; cur.e = i + len;
          } else {
            cur = null;
            if (!sp) sp = { str: '', s: i, k: K_SOFT };
            sp.str += ch;
            if (k > sp.k) sp.k = k;
          }
          i += len;
        }
        return [pcs, seps];
      };
      let [pcs, seps] = parse(false);
      // апостроф разделяет только одиночные буквы (х'у'й) и в латинице — одну букву спереди (s'ebatsya, v'ebat);
      // иначе это часть слова: «ъ» (от'ебись, п'ять), don't, bly'a
      if (seps.some(x => /['’‘`´ʼ]/.test(x.str)) && !pcs.every(p => letterUnit(p.w)) &&
        !(latin && pcs.length === 2 && /^[bcdfghjklmnpqrstvwxz]$/.test(pcs[0].w))) [pcs, seps] = parse(true);
      for (const x of seps) {
        if (x.k === K_SOFT && x.str.indexOf('..') >= 0) x.k = K_HARD;    // многоточие — конец фразы
        let mask = x.str.length <= 2;
        for (let j = 0; j < x.str.length && mask; j++) mask = MASK_CH.indexOf(x.str[j]) >= 0;
        x.mask = mask;
      }
      if (!pcs.length) return false;
      const single = p => p.w.length === 1;
      const allSingle = pcs.every(p => letterUnit(p.w));
      // можно ли склеить куски k и k+1
      const glue = k => {
        const x = seps[k];
        if (x.k === K_SOFT) return !twoWords(pcs[k].w, pcs[k + 1].w);
        if (allSingle) return true;
        // эмодзи: после одиночной буквы (х😂уй, с😂ука), но не после гласной (и😂обновление, е😂бывает)
        if (x.k === K_EMO) return single(pcs[k]) && (single(pcs[k + 1]) || !VOWEL.test(pcs[k].w));
        return false;
      };
      // сегменты — склеиваемые подряд куски
      const segs = [];
      let seg = [0];
      for (let k = 0; k < seps.length; k++) {
        if (glue(k)) seg.push(k + 1);
        else { segs.push(seg); seg = [k + 1]; }
      }
      segs.push(seg);
      // Инициалы и сокращения: «Е.Б.», «Е.Б.Иванова» — две одиночные буквы через точку не склеиваем
      const initials = sg => {
        if (sg.length < 2 || !single(pcs[sg[0]]) || !single(pcs[sg[1]]) || seps[sg[0]].str !== '.') return false;
        if (sg.length === 2) return true;
        if (single(pcs[sg[2]])) return false;
        const a = orig(pcs[sg[0]].s, pcs[sg[1]].e), b = orig(pcs[sg[2]].s, pcs[sg[2]].e);
        return a === a.toUpperCase() && /^\p{Lu}\p{Ll}/u.test(b);
      };
      let found = false;
      for (const sg of segs) {
        const list = sg.map(k => pcs[k]);
        if (list.length === 1) { if (list[0].w.length >= 2 && piece(list[0])) found = true; continue; }
        if (initials(sg)) {
          // «х.й» — маска; «Ж.Д.», «ж.д», «Х.Е.», «Е.А.», «х.ч» — инициалы и сокращения
          const o = orig(list[0].s, list[1].e);
          if (sg.length === 2 && o === o.toLowerCase() && low[list[1].e] !== '.' && maskTry(list, [seps[sg[0]]], 'hui')) found = true;
        } else {
          let w = '';
          const ix = [];
          for (const p of list) { for (let j = 0; j < p.w.length; j++) ix.push(p.s + j); w += p.w; }
          const hit = matchFull(w, C);
          if (hit && !proper(hit, w, list[0].s, list[list.length - 1].e)) { pushW(hit, w, ix, list[list.length - 1].e); found = true; continue; }
          if (maskTry(list, sg.slice(1).map(k => seps[k - 1]))) { found = true; continue; }
        }
        // по кускам: одиночные буквы подряд (3 и больше) склеиваем, остальные — как отдельные слова
        let run = [];
        const flush = () => {
          if (run.length >= 3) {
            let w = '';
            const ix = [];
            for (const p of run) { ix.push(p.s); w += p.w; }
            const hit = matchFull(w, C);
            if (hit) { pushW(hit, w, ix, run[run.length - 1].e); found = true; }
          }
          run = [];
        };
        for (const p of list) {
          if (single(p)) { run.push(p); continue; }
          flush();
          if (piece(p)) found = true;
        }
        flush();
      }
      // маска через «!», «?» и «..» — они делят слово на сегменты
      if (!found && seps.some(x => x.mask && x.k === K_HARD)) {
        let from = 0;
        for (let k = 0; k <= seps.length; k++) {
          if (k < seps.length && (seps[k].mask || seps[k].k === K_SOFT)) continue;
          if (k > from && maskTry(pcs.slice(from, k + 1), seps.slice(from, k))) found = true;
          from = k + 1;
        }
      }
      return found;
    };
    const piece = p => {
      if (C.white.has(p.w)) return false;
      const hit = matchFull(p.w, C);
      if (!hit || proper(hit, p.w, p.s, p.e)) return false;
      push(p.s + (hit.off || 0), p.e, hit, p.w.length - (hit.off || 0));
      return true;
    };

    // одно слово [cs, ce): целиком без разделителей, иначе по кускам («тебе.бля», «привет,х.у.й»)
    const word = (cs, ce) => {
      const core = low.slice(cs, ce);
      if (C.white.has(core)) return true;
      if (!NOT_LETTER.test(core)) return plainWord(cs, ce);
      return sepWord(cs, ce);
    };

    // «буква» для «х у й»: одна буква, повторённая буква («б л яя т ь») или сочетание-подобие (}{ у й, b l ya t)
    const runTok = t => {
      const n = t.ce - t.cs;
      return n > 0 && letterUnit(low.slice(t.cs, t.ce));
    };
    // между буквами — 1–2 пробела, после буквы можно одну точку или запятую («х. у. й», «х, у, й»)
    const runGap = (a, b) => b.lead === 0 && b.s - a.e <= 2 &&
      (a.trail === 0 || (a.trail === 1 && (low[a.ce] === '.' || low[a.ce] === ',')));

    for (let i = 0; i < toks.length; i++) {
      const t = toks[i];
      if (t.ce <= t.cs) continue;
      // «х у й», «б л я т ь» — 3+ одиночных буквы через пробел
      if (runTok(t)) {
        let j = i;
        while (j + 1 < toks.length && runTok(toks[j + 1]) && runGap(toks[j], toks[j + 1])) j++;
        if (j - i >= 2) {
          let rw = '';
          const ix = [];
          for (let k = i; k <= j; k++) { for (let q = toks[k].cs; q < toks[k].ce; q++) ix.push(k); rw += low.slice(toks[k].cs, toks[k].ce); }
          for (let k = i; k <= j - 2; k++) {
            // начинать не с первой буквы можно только после одного слова-буквы («я х у й»), но не «т е б е», «в с е б е»
            if (k > i && (k > i + 1 || !ONE_LETTER.has(low.slice(toks[i].cs, toks[i].ce)))) break;
            const from = ix.indexOf(k);
            const w = rw.slice(from);
            const hit = matchFull(w, C);
            if (hit) {
              const tk = ix[from + (hit.off || 0)];
              push(toks[tk].cs, toks[j].ce, hit, w.length - (hit.off || 0));
              break;
            }
          }
          i = j;
          continue;
        }
      }
      // «@» в начале — это «а» (@хуеть) или упоминание (@Suka_Chan): сначала как букву, потом без неё
      if (!word(t.cs, t.ce) && low[t.cs] === '@') word(t.cs + 1, t.ce);
    }
    if (covered) hits.sort((a, b) => a.s - b.s);
    // позиции — в исходный текст
    if (P.st) for (const h of hits) { h.e = P.en[h.e - 1]; h.s = P.st[h.s]; }
    return hits;
  }

  // Свои слова из нескольких слов («сам дурак») ищутся по всему тексту
  function phraseHits(low, C, hits) {
    const found = [];
    const startOk = i => i === 0 || !/[a-zа-я0-9]/.test(low[i - 1]);
    for (const P of C.phrases) {
      if (!P.first.test(low)) continue;
      let from = 0, r;
      while (from < low.length && (r = unitsFind(P, low, from, startOk))) {
        let e = r.e;
        while (e < low.length && WORD_CH.test(low[e])) e++;       // до конца последнего слова
        found.push({ s: r.s, e, x: P.idx, n: low.slice(r.s, r.e).replace(/\s+/g, '').length });
        from = Math.max(e, r.s + 1);
      }
    }
    found.sort((a, b) => a.s - b.s || b.e - a.e);
    const covered = [];
    let last = -1;
    for (const f of found) {
      if (f.s < last) continue;
      hits.push({ s: f.s, e: f.e, g: 'extra', x: f.x, n: f.n });
      covered.push([f.s, f.e]);
      last = f.e;
    }
    return covered;
  }

  // ---------------------------------------------------------------- компиляция
  const KINDS = ['word', 'phrase', 'text', 'command'];

  function detectKind(pattern) {
    const s = String(pattern == null ? '' : pattern).trim();
    if (s[0] === '!') return 'command';
    if (/\s/.test(s)) return 'phrase';
    // нет букв и это не просто число (<3, ))))) → подстрока где угодно
    if (!/\p{L}/u.test(s) && !/^\p{N}+$/u.test(s)) return 'text';
    return 'word';
  }

  function image(img) {
    return img && typeof img === 'object' && typeof img.url === 'string' && /^(?:https:\/\/|\/img\/)/.test(img.url) ? img : null;
  }

  const norm = s => lower(String(s == null ? '' : s));
  // ё и е — одна буква в любом режиме, регистр остаётся: «ухтрём» = «ухтрем», «ЁЛКА» = «ЕЛКА»
  const yo = s => s.replace(/ё/g, 'е').replace(/Ё/g, 'Е');

  // Буква правила → RegExp. «Все вариации регистра»: к → [кК], е/ё → [еёЕЁ]; «точно как написано»: е/ё → [её], Е/Ё → [ЕЁ]
  function charRe(ch, anyCase) {
    if (ch === 'е' || ch === 'ё') return anyCase ? '[еёЕЁ]' : '[её]';
    if (ch === 'Е' || ch === 'Ё') return anyCase ? '[еёЕЁ]' : '[ЕЁ]';
    if (!anyCase) return escRe(ch);
    const lo = ch.toLowerCase(), up = ch.toUpperCase();
    return lo !== up && lo.length === ch.length && up.length === ch.length ? '[' + escCls(lo + up) + ']' : escRe(ch);
  }
  // Эмодзи бывают с невидимым «модификатором вида» U+FE0F и без него (🏳️‍🌈 и 🏳‍🌈 выглядят
  // одинаково) — в правилах с эмодзи его наличие не важно
  const VS = /[︎️]/g;
  const hasEmoji = s => /\p{Extended_Pictographic}/u.test(s);
  const stripVS = s => String(s == null ? '' : s).replace(VS, '');
  function exactRe(s, anyCase) {
    const emo = hasEmoji(s);
    let out = '';
    for (const ch of emo ? stripVS(s) : s) out += charRe(ch, anyCase) + (emo ? '[\\uFE0E\\uFE0F]?' : '');
    return out;
  }

  // «Формы»: слово на гласную, й или ь — по основе без последней буквы (Евгеха → евгех: Евгеху, Евгехи, Евгехой,
  // евгехин), если в основе хотя бы 3 буквы; иначе — само слово (кот → коты, котик; ишак → ишаки)
  function formsStem(pattern) {
    const p = String(pattern == null ? '' : pattern).trim();
    if (!/[аяоеёиыуюйьАЯОЕЁИЫУЮЙЬ]$/.test(p)) return p;
    const stem = p.slice(0, -1);
    return (stem.match(/\p{L}/gu) || []).length >= 3 ? stem : p;
  }

  // Граница слова правила: рядом не буквы и не цифры — пробел, знаки, эмодзи («синема!», «синема,денс», «(денс)», «#VS»).
  // Через дефис, _ и апостроф — одно слово (синема-синема, VS_bot, VS's), числа через точку или запятую — одно число (1337.5)
  const WORD_START = '(?<![\\p{L}\\p{N}]\\p{M}*)(?<![\\p{L}\\p{N}][-_\'’])(?!(?<=\\p{N}[.,:])\\p{N})';
  const WORD_END = '(?![\\p{L}\\p{N}\\p{M}])(?![-_\'’][\\p{L}\\p{N}])(?!(?<=\\p{N})[.,:]\\p{N})';
  const FORMS_TAIL = '[\\p{L}\\p{N}\\p{M}]*(?:[-_\'’][\\p{L}\\p{N}\\p{M}]+)*';
  // Совпадение правила внутри ссылки (youtube.com/VS, …?t=синема) — не заменяем
  function inUrl(s, start) {
    let a = start;
    while (a > 0 && !/\s/.test(s[a - 1])) a--;
    let b = start;
    while (b < s.length && !/\s/.test(s[b])) b++;
    const u = urlAt(s.slice(a, b));
    return u >= 0 && a + u <= start;
  }

  // Фраза правила: слова подряд, между ними пробелы/знаки. Если слово с края само из знаков («<3», «!!»),
  // между ним и соседом — только пробелы: иначе «a ! ! ! b» дал бы RegExp с долгим перебором
  function phraseSource(r) {
    const words = r.pattern.split(/\s+/);
    let out = exactRe(words[0], r.anyCase);
    for (let i = 1; i < words.length; i++) {
      const a = words[i - 1], b = words[i];
      const loose = !/[\p{P}\p{S}]$/u.test(a) && !/^[\p{P}\p{S}]/u.test(b);
      out += (loose ? '[\\s\\p{P}\\p{S}]+' : '\\s+') + exactRe(b, r.anyCase);
    }
    return out;
  }

  const groupCache = new Map();
  function groupRe(ids, script) {
    const key = script + ':' + ids.join(',');
    if (groupCache.has(key)) return groupCache.get(key);
    const used = ids.filter(id => SOURCES[id] && SOURCES[id][script]);
    const re = used.length ? new RegExp((script.startsWith('strong') ? '' : '^') + '(?:' +
      used.map(id => '(' + SOURCES[id][script] + ')').join('|') + ')') : null;
    const val = { re, ids: used };
    groupCache.set(key, val);
    return val;
  }

  // Слово из настроек (свои слова, исключения) → как текст после нормализации
  const cleanWord = w => normText(w).trim();

  function compile(filters) {
    const f = filters && typeof filters === 'object' ? filters : {};
    const c = f.censor && typeof f.censor === 'object' ? f.censor : {};
    const groups = c.groups && typeof c.groups === 'object' ? c.groups : {};
    const C = {
      censorOn: !!c.enabled,
      mode: ['image', 'stars', 'hide'].includes(c.mode) ? c.mode : 'image',
      image: image(c.image),
      groupImage: {},
      white: new Set(),
      extras: [],
    };

    const on = [];
    for (const g of CENSOR_GROUPS) {
      const gs = groups[g.id] && typeof groups[g.id] === 'object' ? groups[g.id] : {};
      if (typeof gs.enabled === 'boolean' ? gs.enabled : g.defaultOn) on.push(g.id);
      C.groupImage[g.id] = image(gs.image);
    }
    const cyr = groupRe(on, 'cyr'), lat = groupRe(on, 'lat');
    C.cyrRe = cyr.re; C.cyrIds = cyr.ids;
    C.latRe = lat.re; C.latIds = lat.ids;
    const sc = groupRe(on, 'strongCyr'), sl = groupRe(on, 'strongLat');
    C.strongCyr = sc.re; C.strongCyrIds = sc.ids;
    C.strongLat = sl.re; C.strongLatIds = sl.ids;
    C.on = on;

    for (const w of String(c.whitelist || '').split(/[,;\n\r]+/)) {
      const x = cleanWord(w).replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}*]+$/gu, '');
      if (!x) continue;
      C.white.add(x);
      const joined = x.replace(/[^\p{L}\p{N}*@${}]+/gu, '');
      C.white.add(joined);
      if (joined.length > 3) C.white.add(joined.replace(REPEAT3, '$1$1'));
    }

    // свои слова: одно слово — как начало слова; несколько — как фраза по всему тексту
    C.extraOne = [];
    C.extraFirst = new Map();
    C.phrases = [];
    for (const e of Array.isArray(c.extra) ? c.extra : []) {
      const word = cleanWord(e && typeof e === 'object' ? e.word : e);
      if (!word || !/[\p{L}\p{N}]/u.test(word)) continue;
      const idx = C.extras.push({ word, image: image(e && e.image) }) - 1;
      const parts = word.split(/\s+/).map(w => w.replace(/[^\p{L}\p{N}*@${}]+/gu, '')).filter(Boolean);
      if (!parts.length) continue;
      const P = unitsOf(parts.join(' '), parts.length > 1);
      P.idx = idx;
      P.letters = Math.min(2, lettersIn(parts.join('')));     // сколько не цифр нужно в совпадении (см. numOk)
      const u0 = P.units[0];
      const firsts = u0.one.replace(/[*∗]/g, '') + u0.multi.map(x => x[0]).join('');
      if (parts.length > 1) {
        P.first = new RegExp('[' + escCls(firsts) + ']');
        C.phrases.push(P);
      } else {
        const k = C.extraOne.push(P) - 1;
        for (const ch of new Set(firsts)) {
          if (!C.extraFirst.has(ch)) C.extraFirst.set(ch, []);
          C.extraFirst.get(ch).push(k);
        }
      }
    }
    C.anyCensor = !!(C.cyrRe || C.latRe || C.extraOne.length || C.phrases.length);

    // замены на картинки
    const R = { command: [], text: [], phrase: [], word: [] };
    for (const r of Array.isArray(f.rules) ? f.rules : []) {
      if (!r || typeof r !== 'object' || r.enabled === false) continue;
      const pattern = String(r.pattern == null ? '' : r.pattern).trim();
      const img = image(r.image);
      if (!pattern || !img) continue;
      const kind = KINDS.includes(r.kind) ? r.kind : detectKind(pattern);
      try { new RegExp(exactRe(pattern, !!r.anyCase), 'u'); } catch (e) { continue; }   // странные символы — пропускаем правило
      const forms = kind === 'word' && !!r.forms;
      R[kind].push({ id: r.id, kind, pattern, anyCase: !!r.anyCase, forms, stem: forms ? formsStem(pattern) : pattern, image: img });
    }
    // длинные раньше коротких, «точно» раньше «все вариации»
    for (const k of KINDS) R[k].sort((a, b) => b.pattern.length - a.pattern.length || a.anyCase - b.anyCase);
    C.cmdRules = R.command;
    C.textRules = R.text;
    C.textRe = R.text.length ? new RegExp(R.text.map(r => '(' + exactRe(r.pattern, r.anyCase) + ')').join('|'), 'gu') : null;
    C.phraseRules = R.phrase;
    C.phraseRuleRe = R.phrase.length ? new RegExp('(?<![\\p{L}\\p{N}_])(?:' + R.phrase.map(r =>
      '(' + phraseSource(r) + ')').join('|') + ')(?![\\p{L}\\p{N}_])', 'gu') : null;
    C.wordRules = R.word;
    // «формы»: после основы — ещё буквы и цифры (Евгеху, котик), и через дефис тоже (пидормаус-кот — одной картинкой);
    // каждый кусок после дефиса начинается с дефиса — нет неоднозначности и долгих переборов
    C.wordRe = R.word.length ? new RegExp(WORD_START + '(?:' + R.word.map(r =>
      '(' + exactRe(r.stem, r.anyCase) + (r.forms ? FORMS_TAIL : '') + ')').join('|') + ')' + WORD_END, 'gu') : null;
    // смайлы платформ (Twitch <3, 7TV, эмодзи YouTube :grinning_face:) — по имени целиком
    C.emoteRules = [].concat(R.text, R.phrase, R.word);
    C.emoteExact = new Map();
    C.emoteAny = new Map();
    C.emoteForms = [];
    C.emoteRules.forEach((r, i) => {
      const key = stripVS(r.pattern);
      if (r.forms) C.emoteForms.push(i);
      else if (r.anyCase) { if (!C.emoteAny.has(norm(key))) C.emoteAny.set(norm(key), i); }
      else if (!C.emoteExact.has(yo(key))) C.emoteExact.set(yo(key), i);
    });
    C.anyRules = !!(R.command.length || C.textRe || C.phraseRuleRe || C.wordRe);
    return C;
  }

  // ---------------------------------------------------------------- применение
  // Рабочий список: строки — текст, объекты — картинки/смайлы (их больше не трогаем)
  function each(list, fn) {
    let out = null;
    for (let i = 0; i < list.length; i++) {
      const it = list[i];
      const r = typeof it === 'string' && it ? fn(it) : null;
      if (!r) { if (out) out.push(it); continue; }
      if (!out) out = list.slice(0, i);
      for (const x of r) if (x !== '') out.push(x);
    }
    return out || list;
  }

  // words — слова и фразы: в ссылках не заменяем. Символы (смайл «:/») — тоже, иначе «https://…»
  // разорвётся; а эмодзи, приклеенный к концу ссылки, ей не принадлежит — его заменяем
  const ASCII = /^[!-~]+$/;
  function ruleSplit(s, re, rules, words, res) {
    re.lastIndex = 0;
    let m, last = 0, out = null;
    while ((m = re.exec(s))) {
      if (!m[0]) { re.lastIndex++; continue; }
      const r = rules[which(m, 1)];
      if (!r || ((words || ASCII.test(m[0])) && inUrl(s, m.index))) continue;
      (out || (out = [])).push(s.slice(last, m.index), rulePart(r, m[0]));
      last = m.index + m[0].length;
    }
    if (!out) return null;
    res.replaced = true;
    out.push(s.slice(last));
    return out;
  }

  const rulePart = (r, orig) => ({ t: 'emote', url: r.image.url, name: r.image.name || orig, orig, rule: true });

  // Смайл платформы, чьё имя совпадает с правилом (word/text/phrase) → картинка правила
  function emoteRule(p, C) {
    const name = typeof p.name === 'string' ? p.name : '';
    // эмодзи с YouTube приходит картинкой: сверяем и имя (:rainbow_flag:), и сам символ (🏳️‍🌈)
    const ch = typeof p.char === 'string' && p.char ? stripVS(p.char) : '';
    if (!name && !ch) return null;
    let best = -1;
    for (const k of ch ? [stripVS(name), ch] : [stripVS(name)]) {
      if (!k) continue;
      const a = C.emoteExact.get(yo(k)), b = C.emoteAny.get(norm(k));
      if (a !== undefined && (best < 0 || a < best)) best = a;
      if (b !== undefined && (best < 0 || b < best)) best = b;
    }
    for (const i of C.emoteForms) {
      if (best >= 0 && i > best) break;
      const r = C.emoteRules[i];
      if (name && (r.anyCase ? norm(name).startsWith(norm(r.stem)) : yo(name).startsWith(yo(r.stem)))) { best = i; break; }
    }
    return best >= 0 ? rulePart(C.emoteRules[best], p.char || name) : null;
  }

  function stars(orig, n) {
    const first = Array.from(orig)[0] || '*';
    return first + '*'.repeat(Math.max(1, n - 1));
  }

  function censorPart(C, hit, orig) {
    const img = C.mode === 'image'
      ? (hit.g === 'extra' ? (C.extras[hit.x] && C.extras[hit.x].image) || C.image : C.groupImage[hit.g] || C.image)
      : null;
    if (img) return { t: 'emote', url: img.url, name: '***', orig, censor: true };
    return { t: 'text', v: stars(orig, hit.n), orig, censor: true };
  }

  function censorSplit(s, C, res) {
    const hits = scan(s, C);
    if (!hits.length) return null;
    res.censored = true;
    const out = [];
    let last = 0;
    for (const h of hits) {
      if (h.s < last) continue;
      out.push(s.slice(last, h.s), censorPart(C, h, s.slice(h.s, h.e)));
      last = h.e;
    }
    out.push(s.slice(last));
    return out;
  }

  function sameCmd(r, word) {
    return r.anyCase ? norm(r.pattern) === norm(word) : yo(r.pattern) === yo(word);
  }

  // parts — куски сообщения; opts: { rules: false } — без замен, { censor: false } — без цензуры
  function apply(parts, C, opts) {
    const src = Array.isArray(parts) ? parts : [];
    const res = { parts: src, hide: false, censored: false, replaced: false, command: null, commandMatched: false };
    const first = src[0];
    const cm = first && first.t === 'text' && typeof first.v === 'string' ? /^(\s*)(!\S+)/.exec(first.v) : null;
    if (cm) res.command = cm[2];
    const o = opts || {};
    const doRules = !!(C && C.anyRules && o.rules !== false);
    const doCensor = !!(C && C.censorOn && C.anyCensor && o.censor !== false);
    if (!doRules && !doCensor) { res.parts = src.slice(); return res; }

    let list = src.map(p => (p && p.t === 'text' ? String(p.v == null ? '' : p.v) : p));

    if (doRules) {
      // 0) смайлы платформ с именем как у правила (Twitch <3, :grinning_face: с YouTube)
      if (C.emoteRules.length) {
        for (let i = 0; i < list.length; i++) {
          const p = list[i];
          if (!p || typeof p !== 'object' || p.t !== 'emote' || p.rule || p.censor) continue;
          const r = emoteRule(p, C);
          if (r) { if (list === src) list = list.slice(); list[i] = r; res.replaced = true; }
        }
      }
      // 1) команда — первое слово сообщения
      if (cm && C.cmdRules.length) {
        const word = cm[2];
        const bare = word.replace(/[\p{P}\p{S}]+$/u, '');
        let r = null, orig = word;
        for (const x of C.cmdRules) if (sameCmd(x, word)) { r = x; break; }
        if (!r && bare.length > 1 && bare !== word) for (const x of C.cmdRules) if (sameCmd(x, bare)) { r = x; orig = bare; break; }
        if (r) {
          const v = list[0];
          list = [cm[1], rulePart(r, orig), v.slice(cm[1].length + orig.length)].concat(list.slice(1));
          res.commandMatched = true;
          res.replaced = true;
        }
      }
      // 2) символы где угодно → 3) фразы → 4) слова
      if (C.textRe) list = each(list, s => ruleSplit(s, C.textRe, C.textRules, false, res));
      if (C.phraseRuleRe) list = each(list, s => ruleSplit(s, C.phraseRuleRe, C.phraseRules, true, res));
      if (C.wordRe) list = each(list, s => ruleSplit(s, C.wordRe, C.wordRules, true, res));
    }
    // 5) цензура по оставшемуся тексту
    if (doCensor) list = each(list, s => censorSplit(s, C, res));
    res.hide = res.censored && C.mode === 'hide';

    if (!res.replaced && !res.censored) { res.parts = src.slice(); return res; }
    // обратно в куски; соседний простой текст склеиваем
    const out = [];
    for (const it of list) {
      if (typeof it !== 'string') { out.push(it); continue; }
      if (!it) continue;
      const prev = out[out.length - 1];
      if (prev && prev.t === 'text' && prev.plain) prev.v += it;
      else out.push({ t: 'text', v: it, plain: true });
    }
    for (const p of out) if (p.plain) delete p.plain;
    res.parts = out;
    return res;
  }

  // Для «Проверить фразу» в панели: что поймала бы цензура (включённые группы, без учёта общего выключателя)
  function testCensor(text, C) {
    if (!C) return [];
    const s = String(text == null ? '' : text);
    return scan(s, C).map(h => ({ group: h.g, word: s.slice(h.s, h.e) }));
  }

  // Ник, «↪ @ник» ответа, подпись события: мат — звёздочками (как @упоминание в тексте), без замен и картинок,
  // в любом режиме цензуры. Цензура выключена или фильтров нет — текст как есть.
  // Ники повторяются — результат запоминаем (до 500 строк на каждый набор фильтров)
  const NAMES_MAX = 500;
  const nameCache = new WeakMap();      // compile() → Map(текст → результат)
  function censorName(text, C) {
    const s = String(text == null ? '' : text);
    if (!s || !C || typeof C !== 'object' || !C.censorOn || !C.anyCensor) return s;
    let cache = nameCache.get(C);
    if (!cache) nameCache.set(C, (cache = new Map()));
    let out = cache.get(s);
    if (out !== undefined) return out;
    out = '';
    let last = 0;
    for (const h of scan(s, C)) {
      if (h.s < last) continue;
      out += s.slice(last, h.s) + stars(s.slice(h.s, h.e), h.n);
      last = h.e;
    }
    out += s.slice(last);
    if (cache.size >= NAMES_MAX) cache.delete(cache.keys().next().value);
    cache.set(s, out);
    return out;
  }

  // ---------------------------------------------------------------- подсветка обращений (док)
  // highlighter(слова, имена стримера) → (текст) => true, если в тексте есть хоть одно из них:
  // целым словом, без учёта регистра, ё = е, «@» перед словом не мешает. Слова от 5 букв — и в других
  // формах, как «формы» у замен (Максос → Максосу, Максоса; Евгеха → Евгеху). Короткие — только
  // целиком: «макс» не подсветит «максимум». Несколько слов — фраза (между словами любые знаки).
  // Готовая проверка запоминается для одного и того же списка
  const HL_MAX = 20;
  const hlCache = new Map();
  function hlSource(s) {
    const words = s.split(/[^\p{L}\p{N}\p{M}_'’-]+/u).filter(w => /[\p{L}\p{N}]/u.test(w));
    if (!words.length) return null;
    const last = words.pop();
    const forms = (last.match(/\p{L}/gu) || []).length >= 5 && /^[\p{L}\p{M}]+$/u.test(last);
    const tail = forms ? exactRe(formsStem(last), true) + FORMS_TAIL : exactRe(last, true);
    return words.map(w => exactRe(w, true) + '[\\s\\p{P}\\p{S}]+').join('') + tail;
  }
  function highlighter(words, me) {
    const list = [];
    for (const w of [].concat(Array.isArray(words) ? words : [], Array.isArray(me) ? me : [])) {
      const s = stripVS(String(w == null ? '' : w)).replace(/[\u0000-\u001f\u007f]/g, ' ').replace(/\s+/g, ' ').trim().replace(/^@+/, '').slice(0, 100);
      if (s && /[\p{L}\p{N}]/u.test(s) && !list.includes(s)) list.push(s);
    }
    const key = JSON.stringify(list);
    const hit = hlCache.get(key);
    if (hit) return hit;
    const alts = [];
    for (const s of list) {
      const src = hlSource(s);
      if (!src) continue;
      try { new RegExp(src, 'u'); alts.push('(?:' + src + ')'); } catch (e) {}   // странные символы — пропускаем слово
    }
    const re = alts.length ? new RegExp(WORD_START + '(?:' + alts.join('|') + ')' + WORD_END, 'u') : null;
    const fn = text => !!re && re.test(String(text == null ? '' : text));
    if (hlCache.size >= HL_MAX) hlCache.delete(hlCache.keys().next().value);
    hlCache.set(key, fn);
    return fn;
  }

  G.StreamFilters = { CENSOR_GROUPS, detectKind, formsStem, compile, apply, testCensor, censorName, highlighter };
})();
