/*
 * Core-side glue for GridCraft's font messages (parent page, plain JS, no build step).
 *
 * GridCraft (the iframe, ?host=parent) tells the page which fonts the open workbook uses and
 * draws with whatever faces the page sends it:
 *
 *   iframe -> page   gridcraft:fontsNeeded { names: string[], fonts: [{ name, substitute, class, provided }] }
 *   page -> iframe   gridcraft:addFont     { name, bytes: ArrayBuffer, bold?, italic?, index? }
 *   page -> iframe   gridcraft:setFontMap  { rules: [{ canon, patterns, to, class }] }   (optional)
 *   iframe -> page   gridcraft:fontAdded { name } | gridcraft:fontFailed { name, error }
 *
 * Two sources of faces, in this order of preference (GridCraft itself prefers a face supplied under
 * the workbook's own font name over a substitute, whatever order they arrive in):
 *
 *   1. The user's own fonts through Local Font Access (Chrome / Edge on a PC): the real
 *      "ＭＳ Ｐゴシック" if the machine has it. Needs a click (user activation) and a permission
 *      prompt, so it is offered as a button, never run on load.
 *   2. Substitute faces served by Core (OFL fonts: BIZ UD, Noto JP, Zen Maru, Dela Gothic One),
 *      fetched on demand: only the families the workbook needs.
 *
 * Usage:
 *   const glue = GridcraftFonts.attach({
 *     iframe: document.querySelector('#gridcraft'),
 *     fontBase: '/vendor/gridcraft-fonts/',           // where the .ttf files below are served
 *     button: document.querySelector('#use-my-fonts'), // optional: shown only when Local Font Access exists
 *   });
 *
 * Nothing here is GridCraft-specific beyond the message names, so it can be reused by any host.
 */
(function (global) {
  'use strict';

  // Substitute family (as GridCraft's table names it) -> files under fontBase (regular, bold).
  const SUBSTITUTE_FILES = {
    'BIZ UDPGothic': ['BIZUDPGothic-Regular.ttf', 'BIZUDPGothic-Bold.ttf'],
    'BIZ UDGothic': ['BIZUDGothic-Regular.ttf', 'BIZUDGothic-Bold.ttf'],
    'BIZ UDPMincho': ['BIZUDPMincho-Regular.ttf', 'BIZUDPMincho-Bold.ttf'],
    'BIZ UDMincho': ['BIZUDMincho-Regular.ttf', 'BIZUDMincho-Bold.ttf'],
    'Noto Sans JP': ['NotoSansJP-Regular.ttf', 'NotoSansJP-Bold.ttf'],
    'Noto Serif JP': ['NotoSerifJP-Regular.ttf', 'NotoSerifJP-Bold.ttf'],
    'Zen Maru Gothic': ['ZenMaruGothic-Regular.ttf', 'ZenMaruGothic-Bold.ttf'],
    'Dela Gothic One': ['DelaGothicOne-Regular.ttf'],
  };

  // The same folding GridCraft uses to compare font names: NFKC, lower case, no white space.
  function normalize(name) {
    return String(name).trim().replace(/^@/, '').normalize('NFKC').toLowerCase().replace(/\s+/g, '');
  }

  // Names a real font may carry on the machine for a workbook name (English and Japanese spellings).
  // GridCraft also folds these, so any one of them is enough; this only helps pick the right file.
  const REAL_NAMES = {
    'mspゴシック': ['MS PGothic', 'ＭＳ Ｐゴシック'],
    'msゴシック': ['MS Gothic', 'ＭＳ ゴシック'],
    'msp明朝': ['MS PMincho', 'ＭＳ Ｐ明朝'],
    'ms明朝': ['MS Mincho', 'ＭＳ 明朝'],
  };

  function attach(options) {
    const iframe = options.iframe;
    const fontBase = (options.fontBase || '/').replace(/\/?$/, '/');
    const cache = new Map(); // file name -> Promise<ArrayBuffer>
    const sent = new Set(); // "name|style" already sent in this page's life
    let lastNeeds = [];
    let localFonts = null; // FontData[] once the user allowed it

    function post(message, transfer) {
      if (iframe.contentWindow) iframe.contentWindow.postMessage(message, location.origin, transfer || []);
    }

    function fetchFont(file) {
      if (!cache.has(file)) {
        cache.set(
          file,
          fetch(fontBase + file).then((r) => {
            if (!r.ok) throw new Error(file + ': HTTP ' + r.status);
            return r.arrayBuffer();
          })
        );
        cache.get(file).catch(() => cache.delete(file)); // a failure is retried next time
      }
      return cache.get(file);
    }

    function addFont(name, buffer, bold, italic, key) {
      if (key && sent.has(key)) return;
      if (key) sent.add(key);
      // Copy: a cached buffer is transferred (and emptied) by postMessage.
      const bytes = buffer.slice(0);
      post({ type: 'gridcraft:addFont', name, bytes, bold, italic }, [bytes]);
    }

    // 2. Substitutes: only the ones the workbook needs and nothing has covered yet.
    async function fetchSubstitutes(fonts) {
      const wanted = new Set();
      for (const f of fonts) {
        if (!f.provided && f.substitute && SUBSTITUTE_FILES[f.substitute]) wanted.add(f.substitute);
      }
      for (const family of wanted) {
        const [regular, bold] = SUBSTITUTE_FILES[family];
        try {
          addFont(family, await fetchFont(regular), false, false, family + '|regular');
          if (bold) addFont(family, await fetchFont(bold), true, false, family + '|bold');
        } catch (e) {
          console.warn('gridcraft fonts: substitute ' + family + ' not loaded; the sheet keeps its default face', e);
        }
      }
    }

    // 1. Real fonts from the user's machine, if they allowed Local Font Access.
    async function sendRealFonts(fonts) {
      if (!localFonts) return;
      for (const f of fonts) {
        if (f.provided === 'real') continue;
        const norm = normalize(f.name);
        const spellings = [f.name].concat(REAL_NAMES[norm] || []).map(normalize);
        const hits = localFonts.filter((d) => spellings.includes(normalize(d.family)) || spellings.includes(normalize(d.fullName)));
        for (const d of hits) {
          const italic = /italic|oblique/i.test(d.style);
          const bold = /bold|black|heavy/i.test(d.style);
          const key = 'real:' + f.name + '|' + d.style;
          if (sent.has(key)) continue;
          try {
            const buffer = await (await d.blob()).arrayBuffer();
            // A .ttc holds several faces (msgothic.ttc: MS Gothic, MS PGothic, MS UI Gothic);
            // GridCraft picks the face whose family name matches `name`.
            addFont(f.name, buffer, bold, italic, key);
          } catch (e) {
            console.warn('gridcraft fonts: could not read ' + d.fullName, e);
          }
        }
      }
    }

    async function serve(fonts) {
      lastNeeds = fonts;
      await sendRealFonts(fonts); // real first; GridCraft prefers it anyway
      await fetchSubstitutes(fonts);
    }

    global.addEventListener('message', (event) => {
      if (event.source !== iframe.contentWindow || event.origin !== location.origin) return;
      const data = event.data || {};
      if (data.type === 'gridcraft:fontsNeeded') serve(data.fonts || []);
      else if (data.type === 'gridcraft:fontFailed') console.warn('gridcraft font refused:', data.name, data.error);
    });

    // The button: call from a click handler only (queryLocalFonts needs user activation, once).
    async function useMyFonts() {
      if (!('queryLocalFonts' in global)) return false;
      if (localFonts) return true;
      try {
        // The browser asks the user; the prompt names this site and says it can see installed fonts.
        localFonts = await global.queryLocalFonts();
      } catch (e) {
        // NotAllowedError (declined, or no click) / SecurityError (iframe without the permission):
        // nothing is lost; the substitutes keep the sheet readable.
        console.info('gridcraft fonts: local fonts not available, using substitutes', e && e.name);
        localFonts = null;
        return false;
      }
      await serve(lastNeeds);
      return true;
    }

    const button = options.button;
    if (button) {
      if (!('queryLocalFonts' in global)) {
        button.hidden = true; // Firefox, Safari, iPad: substitutes only
      } else {
        button.title =
          'このPCにインストールされているフォント（ＭＳ Ｐゴシックなど）を、Excelに近い見た目で表示するためにだけ使います。' +
          'フォントの一覧は外部へ送信されません。ブラウザの確認画面で「許可」を選んでください。';
        button.addEventListener('click', async () => {
          const ok = await useMyFonts();
          button.textContent = ok ? 'このPCのフォントを使用中' : 'このPCのフォントは使えません（代わりのフォントで表示中）';
          button.disabled = ok;
        });
      }
    }

    return { useMyFonts, setFontMap: (rules) => post({ type: 'gridcraft:setFontMap', rules }) };
  }

  global.GridcraftFonts = { attach, normalize, SUBSTITUTE_FILES };
})(window);
