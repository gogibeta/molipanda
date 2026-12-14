/// Document-start anti-detect stealth script injected into Moli via `--document-start-script-file`.
/// Addresses Moli's known ScrapeOps fingerprint gaps:
/// 1. Empty GPU/WebGL vendor & renderer strings
/// 2. Missing navigator.userAgentData (Client Hints JS API)
/// 3. Empty navigator.plugins / mimeTypes & zero mediaDevices
/// 4. Screen geometry (availHeight == height, missing taskbar offset)
/// 5. Automation flag suppression & Function.prototype.toString native masking
pub const STEALTH_INIT_SCRIPT: &str = r#"
(() => {
  if (window.__mp_stealth_applied) return;
  Object.defineProperty(window, '__mp_stealth_applied', { value: true, enumerable: false });

  const nativeToString = Function.prototype.toString;
  const maskedFns = new WeakSet();
  const maskFn = (fn, name) => {
    try {
      if (name) Object.defineProperty(fn, 'name', { value: name, configurable: true });
      maskedFns.add(fn);
    } catch (_) {}
    return fn;
  };
  try {
    const patchedToString = function toString() {
      if (maskedFns.has(this)) {
        return `function ${this.name || ''}() { [native code] }`;
      }
      return nativeToString.call(this);
    };
    maskedFns.add(patchedToString);
    Function.prototype.toString = patchedToString;
  } catch (_) {}

  // 1. Suppress navigator.webdriver
  try {
    Object.defineProperty(Navigator.prototype, 'webdriver', {
      get: maskFn(() => false, 'get webdriver'),
      configurable: true,
    });
  } catch (_) {}

  // 2. Realistic navigator.userAgentData matching Chrome 156 on Windows
  try {
    if (!navigator.userAgentData) {
      const brands = [
        { brand: 'Chromium', version: '156' },
        { brand: 'Google Chrome', version: '156' },
        { brand: 'Not-A.Brand', version: '99' }
      ];
      const fullVersionList = [
        { brand: 'Chromium', version: '156.0.8078.74' },
        { brand: 'Google Chrome', version: '156.0.8078.74' },
        { brand: 'Not-A.Brand', version: '99.0.0.0' }
      ];
      const uaData = {
        brands,
        mobile: false,
        platform: 'Windows',
        getHighEntropyValues: maskFn(async (hints) => {
          const out = { brands, mobile: false, platform: 'Windows' };
          const all = {
            architecture: 'x86',
            bitness: '64',
            model: '',
            platformVersion: '15.0.0',
            uaFullVersion: '156.0.8078.74',
            fullVersionList,
            wow64: false,
            formFactors: ['Desktop']
          };
          for (const h of (hints || [])) {
            if (h in all) out[h] = all[h];
          }
          return out;
        }, 'getHighEntropyValues'),
        toJSON: maskFn(() => ({ brands, mobile: false, platform: 'Windows' }), 'toJSON')
      };
      Object.defineProperty(Navigator.prototype, 'userAgentData', {
        get: maskFn(() => uaData, 'get userAgentData'),
        configurable: true,
      });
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
  try {
    const VENDOR = 'Google Inc. (Intel)';
    const RENDERER = 'ANGLE (Intel, Intel(R) UHD Graphics 630 (0x00003E9B) Direct3D11 vs_5_0 ps_5_0, D3D11)';
    const patchWebGL = (proto) => {
      if (!proto || !proto.getParameter) return;
      const origGetParam = proto.getParameter;
      proto.getParameter = maskFn(function getParameter(param) {
        if (param === 37445) return VENDOR;
        if (param === 37446) return RENDERER;
        return origGetParam.call(this, param);
      }, 'getParameter');
      if (proto.getExtension) {
        const origGetExt = proto.getExtension;
        proto.getExtension = maskFn(function getExtension(name) {
          if (name === 'WEBGL_debug_renderer_info') {
            return origGetExt.call(this, name) || {
              UNMASKED_VENDOR_WEBGL: 37445,
              UNMASKED_RENDERER_WEBGL: 37446
            };
          }
          return origGetExt.call(this, name);
        }, 'getExtension');
      }
    };
    if (typeof WebGLRenderingContext !== 'undefined') patchWebGL(WebGLRenderingContext.prototype);
    if (typeof WebGL2RenderingContext !== 'undefined') patchWebGL(WebGL2RenderingContext.prototype);
  } catch (_) {}

  // 5. Realistic screen.availHeight (account for Windows taskbar)
  try {
    if (window.screen && window.screen.height > 100 && window.screen.availHeight === window.screen.height) {
      const targetAvail = window.screen.height - 40;
      Object.defineProperty(Screen.prototype, 'availHeight', {
        get: maskFn(() => targetAvail, 'get availHeight'),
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

  // 8. Ensure window.chrome runtime stub exists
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
    }
  } catch (_) {}
})();
"#;

pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/156.0.8078.74 Safari/537.36";
