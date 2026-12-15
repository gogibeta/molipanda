/// Document-start anti-detect stealth script injected into Moli via `--document-start-script-file`.
/// Addresses Moli's known ScrapeOps fingerprint gaps:
/// 1. Empty GPU/WebGL vendor & renderer strings
/// 2. Missing navigator.userAgentData (Client Hints JS API)
/// 3. Empty navigator.plugins / mimeTypes & zero mediaDevices
/// 4. Screen geometry (availHeight == height, missing taskbar offset)
/// 5. Automation flag suppression & Function.prototype.toString native masking
pub const STEALTH_INIT_SCRIPT: &str = r#"
(() => {
  // Replaced by MoliProcess with the real host OS (linux / macos / windows).
  const TARGET_OS = '__MP_TARGET_OS__';
  const IS_LINUX = TARGET_OS === 'linux';
  const IS_MAC = TARGET_OS === 'macos';
  const PLATFORM_NAME = IS_LINUX ? 'Linux' : (IS_MAC ? 'macOS' : 'Windows');
  const PLATFORM_STR = IS_LINUX ? 'Linux x86_64' : (IS_MAC ? 'MacIntel' : 'Win32');
  const PLATFORM_VERSION = IS_LINUX ? '6.8.0' : (IS_MAC ? '14.0.0' : '19.0.0');

  const nativeToString = Function.prototype.toString;
  const maskedFns = new WeakSet();
  const maskFn = (fn, name) => {
    try {
      if (name) Object.defineProperty(fn, 'name', { value: name, configurable: true });
      maskedFns.add(fn);
    } catch (_) {}
    return fn;
  };
  // v0.6.3: Leave Function.prototype.toString 100% native (eliminates hasToStringProxy stealth lie)

  // 1. Suppress navigator.webdriver cleanly with Chrome-native enumerable descriptor
  try {
    if ('webdriver' in navigator) {
      try { delete navigator.webdriver; } catch (_) {}
    }
    const desc = Object.getOwnPropertyDescriptor(Navigator.prototype, 'webdriver');
    if (!desc || navigator.webdriver !== false) {
      Object.defineProperty(Navigator.prototype, 'webdriver', {
        get: maskFn(() => false, 'get webdriver'),
        enumerable: true,
        configurable: true,
      });
    }
  } catch (_) {}

  // 1b. Remove desktop ontouchstart contradiction when maxTouchPoints === 0
  try {
    if ((navigator.maxTouchPoints || 0) === 0) {
      try { delete window.ontouchstart; } catch (_) {}
      try { if (typeof Document !== 'undefined') delete Document.prototype.ontouchstart; } catch (_) {}
      try { if (typeof HTMLElement !== 'undefined') delete HTMLElement.prototype.ontouchstart; } catch (_) {}
    }
  } catch (_) {}

  // 2. navigator.platform and userAgentData must agree with the User-Agent
  // and with the real host OS. A Windows UA on Linux (or the reverse) is one of
  // the strongest Cloudflare challenge triggers.
  try {
    Object.defineProperty(Navigator.prototype, 'platform', {
      get: maskFn(() => PLATFORM_STR, 'get platform'),
      enumerable: true,
      configurable: true,
    });
  } catch (_) {}

  try {
    // Always replace the engine's hard-coded UA-CH (Moli advertises a future
    // Chrome 156, which Cloudflare treats as suspicious) with the current 154
    // set that matches the User-Agent.
    if (true) {
      // Real Chrome's greased brand uses a colon (Not:A-Brand), not a hyphen.
      // Cloudflare validates this list; a malformed brand can leave the
      // non-interactive Turnstile proof spinning forever.
      const brands = [
        { brand: 'Not:A-Brand', version: '99' },
        { brand: 'Chromium', version: '154' },
        { brand: 'Google Chrome', version: '154' }
      ];
      const fullVersionList = [
        { brand: 'Not:A-Brand', version: '99.0.0.0' },
        { brand: 'Chromium', version: '154.0.0.0' },
        { brand: 'Google Chrome', version: '154.0.0.0' }
      ];
      const uaData = {
        brands,
        mobile: false,
        platform: PLATFORM_NAME,
        getHighEntropyValues: maskFn(async (hints) => {
          const out = { brands, mobile: false, platform: PLATFORM_NAME };
          const all = {
            architecture: 'x86',
            bitness: '64',
            model: '',
            platformVersion: PLATFORM_VERSION,
            uaFullVersion: '154.0.0.0',
            fullVersionList,
            wow64: false,
            formFactors: ['Desktop']
          };
          for (const h of (hints || [])) {
            if (h in all) out[h] = all[h];
          }
          return out;
        }, 'getHighEntropyValues'),
        toJSON: maskFn(() => ({ brands, mobile: false, platform: PLATFORM_NAME }), 'toJSON')
      };
      try {
        Object.defineProperty(Navigator.prototype, 'userAgentData', {
          get: maskFn(() => uaData, 'get userAgentData'),
          configurable: true,
        });
      } catch (_) {
        Object.defineProperty(navigator, 'userAgentData', {
          value: uaData, configurable: true,
        });
      }
    }
  } catch (_) {}

  // 3. Realistic hardwareConcurrency & deviceMemory
  try {
    if (!navigator.hardwareConcurrency || navigator.hardwareConcurrency < 2) {
      Object.defineProperty(Navigator.prototype, 'hardwareConcurrency', {
        get: maskFn(() => 8, 'get hardwareConcurrency'),
        configurable: true,
      });
    }
    if (!navigator.deviceMemory) {
      Object.defineProperty(Navigator.prototype, 'deviceMemory', {
        get: maskFn(() => 8, 'get deviceMemory'),
        configurable: true,
      });
    }
  } catch (_) {}

  // 4. WebGL UNMASKED_VENDOR_WEBGL / UNMASKED_RENDERER_WEBGL spoofing
  // v0.6.0: Never report SwiftShader on Linux (instant CreepJS headless flag);
  // present a realistic Mesa Intel UHD Graphics 630 Linux renderer instead.
  try {
    const VENDOR = 'Google Inc. (Intel)';
    const RENDERER = IS_LINUX
      ? 'ANGLE (Intel, Mesa Intel(R) UHD Graphics 630 (CFL GT2), OpenGL 4.6)'
      : 'ANGLE (Intel, Intel(R) UHD Graphics 630 (0x00003E9B) Direct3D11 vs_5_0 ps_5_0, D3D11)';
    const patchWebGL = (proto) => {
      if (!proto || !proto.getParameter) return;
      const origGetParam = proto.getParameter;
      proto.getParameter = maskFn(({ getParameter(param) {
        // 0x1F00 VENDOR / 0x1F01 RENDERER are the non-debug strings every real
        // Chromium returns; leaving them empty while spoofing only the debug
        // ones is a strong headless tell.
        if (param === 0x1F00) return 'WebKit';
        if (param === 0x1F01) return 'WebKit WebGL';
        if (param === 37445) return VENDOR;
        if (param === 37446) return RENDERER;
        return origGetParam.call(this, param);
      } }).getParameter, 'getParameter');
      if (proto.getExtension) {
        const origGetExt = proto.getExtension;
        proto.getExtension = maskFn(({ getExtension(name) {
          if (name === 'WEBGL_debug_renderer_info') {
            return origGetExt.call(this, name) || {
              UNMASKED_VENDOR_WEBGL: 37445,
              UNMASKED_RENDERER_WEBGL: 37446
            };
          }
          return origGetExt.call(this, name);
        } }).getExtension, 'getExtension');
      }
    };
    // v0.6.4: Only wrap WebGL getParameter when the engine returns empty or SwiftShader/llvmpipe;
    // when the engine already exposes a native GPU string (patched Moli or Tier 3 Chromium), keep getParameter 100% native.
    let needsWebglPatch = true;
    try {
      const c = document.createElement('canvas');
      const g = c && (c.getContext('webgl') || c.getContext('experimental-webgl'));
      if (g) {
        const dbg = g.getExtension('WEBGL_debug_renderer_info');
        const ren = dbg ? String(g.getParameter(dbg.UNMASKED_RENDERER_WEBGL) || '') : String(g.getParameter(37446) || '');
        if (ren && !/swiftshader|llvmpipe|software/i.test(ren)) needsWebglPatch = false;
      }
    } catch (_) {}
    if (needsWebglPatch) {
      if (typeof WebGLRenderingContext !== 'undefined') patchWebGL(WebGLRenderingContext.prototype);
      if (typeof WebGL2RenderingContext !== 'undefined') patchWebGL(WebGL2RenderingContext.prototype);
    }
  } catch (_) {}

  // 5. Realistic screen.availHeight (desktop taskbar offset)
  try {
    if (window.screen && window.screen.height > 200 && window.screen.availHeight === window.screen.height) {
      const bar = IS_LINUX ? 32 : 40;
      const targetAvail = window.screen.height - bar;
      Object.defineProperty(Screen.prototype, 'availHeight', {
        get: maskFn(() => targetAvail, 'get availHeight'),
        enumerable: true,
        configurable: true,
      });
    }
  } catch (_) {}

  // 6. Realistic Chrome PDF plugins if empty
  try {
    if (!navigator.plugins || navigator.plugins.length === 0) {
      const fakePlugins = [
        { name: 'PDF Viewer', filename: 'internal-pdf-viewer', description: 'Portable Document Format', length: 2 },
        { name: 'Chrome PDF Viewer', filename: 'internal-pdf-viewer', description: 'Portable Document Format', length: 2 },
        { name: 'Chromium PDF Viewer', filename: 'internal-pdf-viewer', description: 'Portable Document Format', length: 2 },
        { name: 'Microsoft Edge PDF Viewer', filename: 'internal-pdf-viewer', description: 'Portable Document Format', length: 2 },
        { name: 'WebKit built-in PDF', filename: 'internal-pdf-viewer', description: 'Portable Document Format', length: 2 }
      ];
      fakePlugins.item = maskFn((i) => fakePlugins[i] || null, 'item');
      fakePlugins.namedItem = maskFn((n) => fakePlugins.find(p => p.name === n) || null, 'namedItem');
      fakePlugins.refresh = maskFn(() => {}, 'refresh');
      Object.defineProperty(Navigator.prototype, 'plugins', {
        get: maskFn(() => fakePlugins, 'get plugins'),
        configurable: true,
      });
    }
  } catch (_) {}

  // 7. Plausible mediaDevices.enumerateDevices() if empty
  try {
    if (navigator.mediaDevices && navigator.mediaDevices.enumerateDevices) {
      const origEnum = navigator.mediaDevices.enumerateDevices.bind(navigator.mediaDevices);
      navigator.mediaDevices.enumerateDevices = maskFn(async () => {
        try {
          const list = await origEnum();
          if (list && list.length > 0) return list;
        } catch (_) {}
        return [
          { deviceId: 'default', kind: 'audioinput', label: '', groupId: 'g1' },
          { deviceId: 'default', kind: 'audiooutput', label: '', groupId: 'g1' },
          { deviceId: 'cam1', kind: 'videoinput', label: '', groupId: 'g2' }
        ];
      }, 'enumerateDevices');
    }
  } catch (_) {}

  // 8. Ensure window.chrome runtime stub exists, even when the engine already
  // exposes a partial chrome object (Moli currently has loadTimes/csi/app only).
  try {
    if (!window.chrome) {
      Object.defineProperty(window, 'chrome', {
        value: {
          runtime: {},
          loadTimes: maskFn(() => ({}), 'loadTimes'),
          csi: maskFn(() => ({}), 'csi'),
          app: { isInstalled: false }
        },
        configurable: true,
        writable: true
      });
    } else if (!window.chrome.runtime) {
      try { window.chrome.runtime = {}; } catch (_) {
        Object.defineProperty(window.chrome, 'runtime', { value: {}, configurable: true });
      }
    }
  } catch (_) {}

  // 7b. Trusted Types compatibility. Cloudflare's challenge page requires a
  // TrustedScriptURL for the Worker constructor. Moli's Trusted Types sink
  // rejects a plain string (and the page's policy object is not recognized),
  // which stops the non-interactive proof at a spinner. A default policy plus
  // a Worker wrapper makes the same call Chrome accepts.
  try {
    if (window.trustedTypes && window.Worker) {
      const getPolicy = () => {
        try { if (trustedTypes.defaultPolicy) return trustedTypes.defaultPolicy; } catch (_) {}
        try {
          return trustedTypes.createPolicy('default', {
            createHTML: (s) => s,
            createScript: (s) => s,
            createScriptURL: (s) => s,
            createURL: (s) => s
          });
        } catch (_) { return null; }
      };
      const wrapWorkerArg = (arg) => {
        try {
          if (!trustedTypes || typeof arg !== 'string') return arg;
          const p = getPolicy();
          return p ? p.createScriptURL(arg) : arg;
        } catch (_) { return arg; }
      };
      const NativeWorker = window.Worker;
      const WrappedWorker = new Proxy(NativeWorker, {
        construct(target, args, newTarget) {
          if (args.length > 0) args[0] = wrapWorkerArg(args[0]);
          return Reflect.construct(target, args, newTarget);
        }
      });
      Object.defineProperty(window, 'Worker', {
        value: WrappedWorker, configurable: true, writable: true
      });
    }
  } catch (_) {}

  // 8b. Real Chrome exposes mimeTypes and a PDF viewer flag.
  try {
    if (navigator.mimeTypes && navigator.mimeTypes.length === 0) {
      const fakeMimes = [
        { type: 'application/pdf', suffixes: 'pdf', description: 'Portable Document Format', enabledPlugin: null },
        { type: 'text/pdf', suffixes: 'pdf', description: 'Portable Document Format', enabledPlugin: null }
      ];
      Object.defineProperty(Navigator.prototype, 'mimeTypes', {
        get: maskFn(() => fakeMimes, 'get mimeTypes'),
        configurable: true,
      });
    }
    if (navigator.pdfViewerEnabled === undefined) {
      Object.defineProperty(Navigator.prototype, 'pdfViewerEnabled', {
        get: maskFn(() => true, 'get pdfViewerEnabled'),
        configurable: true,
      });
    }
  } catch (_) {}

  // 8c. Coherent desktop window chrome: screen.height > screen.availHeight >= outerHeight > innerHeight
  try {
    if (window.screen && window.screen.height > 200) {
      const targetOuter = window.screen.availHeight;
      if (window.outerHeight >= window.screen.height || window.outerHeight !== targetOuter) {
        Object.defineProperty(window, 'outerHeight', {
          get: maskFn(() => targetOuter, 'get outerHeight'),
          enumerable: true,
          configurable: true,
        });
      }
      if (window.innerHeight >= targetOuter) {
        const targetInner = targetOuter - 85;
        Object.defineProperty(window, 'innerHeight', {
          get: maskFn(() => targetInner, 'get innerHeight'),
          enumerable: true,
          configurable: true,
        });
        if (typeof VisualViewport !== 'undefined' && VisualViewport.prototype) {
          Object.defineProperty(VisualViewport.prototype, 'height', {
            get: maskFn(() => targetInner, 'get height'),
            enumerable: true,
            configurable: true,
          });
        }
      }
    }
  } catch (_) {}

  // 8d. Patch Worker blob scripts so WorkerGlobalScope matches main window OS/platform/userAgentData
  try {
    if (typeof window.Worker === 'function' && typeof Blob !== 'undefined' && typeof URL !== 'undefined') {
      const workerShim = `(() => {
        try {
          const p = ${JSON.stringify(PLATFORM_STR)};
          if (typeof WorkerNavigator !== 'undefined') {
            Object.defineProperty(WorkerNavigator.prototype, 'platform', { get: () => p, configurable: true });
            const uaData = {
              brands: [
                { brand: 'Not:A-Brand', version: '99' },
                { brand: 'Chromium', version: '154' },
                { brand: 'Google Chrome', version: '154' }
              ],
              mobile: false,
              platform: ${JSON.stringify(PLATFORM_NAME)},
              getHighEntropyValues: async (hints) => {
                const out = { brands: uaData.brands, mobile: false, platform: ${JSON.stringify(PLATFORM_NAME)} };
                const all = { architecture: 'x86', bitness: '64', model: '', platformVersion: ${JSON.stringify(PLATFORM_VERSION)}, uaFullVersion: '154.0.0.0', wow64: false };
                for (const h of (hints || [])) if (h in all) out[h] = all[h];
                return out;
              },
              toJSON: () => ({ brands: uaData.brands, mobile: false, platform: ${JSON.stringify(PLATFORM_NAME)} })
            };
            Object.defineProperty(WorkerNavigator.prototype, 'userAgentData', { get: () => uaData, configurable: true });
          }
        } catch (_) {}
      })();\n`;
      const blobMap = new Map();
      const origCreateObj = URL.createObjectURL.bind(URL);
      URL.createObjectURL = maskFn(function createObjectURL(obj) {
        const u = origCreateObj(obj);
        try {
          if (obj instanceof Blob && (!obj.type || obj.type.includes('javascript') || obj.type.includes('text'))) {
            blobMap.set(u, obj);
          }
        } catch (_) {}
        return u;
      }, 'createObjectURL');
      const BaseWorker = window.Worker;
      const PatchedWorker = new Proxy(BaseWorker, {
        construct(target, args, newTarget) {
          if (args.length > 0 && typeof args[0] === 'string' && blobMap.has(args[0])) {
            try {
              const origBlob = blobMap.get(args[0]);
              const wrapped = new Blob([workerShim, origBlob], { type: 'application/javascript' });
              args[0] = origCreateObj(wrapped);
            } catch (_) {}
          }
          return Reflect.construct(target, args, newTarget);
        }
      });
      maskFn(PatchedWorker, 'Worker');
      Object.defineProperty(window, 'Worker', { value: PatchedWorker, configurable: true, writable: true });
    }
  } catch (_) {}

  // Optional Symbol-keyed DevTools fetch/XHR ring buffer (opt-in via MOLIPANDA_NET_TAP=1;
  // off by default in v0.6.2 to save ~3.2MB/doc heap + eliminate window.fetch.toString leak)
  if (__MP_NET_TAP__) try {
    const SYM = Symbol.for('__mp_net');
    if (!window[SYM]) {
      const buf = [];
      let seq = 1;
      const push = (entry) => {
        if (buf.length >= 200) buf.shift();
        buf.push(entry);
      };
      window[SYM] = buf;

      const origFetch = window.fetch;
      if (typeof origFetch === 'function') {
        window.fetch = function(input, init) {
          const rid = 'mp_' + (seq++);
          const url = typeof input === 'string' ? input : (input && input.url ? input.url : String(input));
          const method = (init && init.method) ? String(init.method).toUpperCase() : ((input && input.method) ? String(input.method).toUpperCase() : 'GET');
          const entry = { request_id: rid, method, url: String(url).slice(0, 300), resource_type: 'Fetch', status: 0, mime_type: '', failed: false, error_text: '', body: '' };
          push(entry);
          return origFetch.apply(this, arguments).then(resp => {
            entry.status = resp.status || 0;
            entry.mime_type = (resp.headers && resp.headers.get('content-type')) ? resp.headers.get('content-type').split(';')[0].trim() : '';
            try {
              resp.clone().text().then(t => { entry.body = String(t || '').slice(0, 16384); }).catch(() => {});
            } catch (_) {}
            return resp;
          }, err => {
            entry.failed = true;
            entry.error_text = String(err || 'fetch failed').slice(0, 200);
            throw err;
          });
        };
      }

      const origOpen = XMLHttpRequest.prototype.open;
      const origSend = XMLHttpRequest.prototype.send;
      XMLHttpRequest.prototype.open = function(method, url) {
        this.__mp_meta = { method: String(method || 'GET').toUpperCase(), url: String(url || '').slice(0, 300) };
        return origOpen.apply(this, arguments);
      };
      XMLHttpRequest.prototype.send = function() {
        const meta = this.__mp_meta || { method: 'GET', url: '' };
        const rid = 'mp_' + (seq++);
        const entry = { request_id: rid, method: meta.method, url: meta.url, resource_type: 'XHR', status: 0, mime_type: '', failed: false, error_text: '', body: '' };
        push(entry);
        this.addEventListener('loadend', () => {
          entry.status = this.status || 0;
          try { entry.mime_type = (this.getResponseHeader('content-type') || '').split(';')[0].trim(); } catch (_) {}
          try { if (typeof this.responseText === 'string') entry.body = this.responseText.slice(0, 16384); } catch (_) {}
        });
        this.addEventListener('error', () => { entry.failed = true; entry.error_text = 'XHR error'; });
        return origSend.apply(this, arguments);
      };
    }
  } catch (_) {}
})();
"#;

#[cfg(target_os = "linux")]
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/154.0.0.0 Safari/537.36";

#[cfg(target_os = "macos")]
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/154.0.0.0 Safari/537.36";

#[cfg(target_os = "windows")]
pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/154.0.0.0 Safari/537.36";
