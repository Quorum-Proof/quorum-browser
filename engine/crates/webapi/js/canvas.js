// HTML Canvas 2D API: DOMMatrixReadOnly, DOMMatrix, ImageData, TextMetrics,
// CanvasGradient, CanvasPattern, Path2D, CanvasRenderingContext2D.
(() => {
  'use strict';

  const win = globalThis;
  const I = win.__anvil_i;

  function define(name, cls) {
    if (I && typeof I.define === 'function') {
      return I.define(name, cls);
    }
    if (cls && cls.prototype && !Object.prototype.hasOwnProperty.call(cls.prototype, Symbol.toStringTag)) {
      Object.defineProperty(cls.prototype, Symbol.toStringTag, {
        value: name,
        writable: false,
        enumerable: false,
        configurable: true,
      });
    }
    Object.defineProperty(win, name, {
      value: cls,
      writable: true,
      enumerable: false,
      configurable: true,
    });
    return cls;
  }

  function makeDOMException(message, name) {
    if (typeof win.DOMException === 'function') {
      return new win.DOMException(message, name);
    }
    if (I && typeof I.DOMException === 'function') {
      return new I.DOMException(message, name);
    }
    const err = new Error(message);
    err.name = name;
    return err;
  }

  const DOM_ERR_RE = /^(SecurityError|IndexSizeError|SyntaxError|InvalidStateError|NotSupportedError):\s*([\s\S]*)$/;
  function rethrowNative(err) {
    if (err && typeof err.message === 'string') {
      const m = DOM_ERR_RE.exec(err.message);
      if (m) throw makeDOMException(m[2], m[1]);
      if (err.message.startsWith('RangeError:')) {
        throw new RangeError(err.message.slice('RangeError:'.length).trim());
      }
    }
    throw err;
  }

  function native() {
    return win.__anvil;
  }

  const B64_CHARS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  function bytesToBase64(bytes) {
    const len = bytes.length;
    if (len === 0) return '';
    const chunks = [];
    const CHUNK = 12288; // divisible by 3
    for (let base = 0; base < len; base += CHUNK) {
      const end = Math.min(base + CHUNK, len);
      let s = '';
      let i = base;
      for (; i + 2 < end; i += 3) {
        const n = (bytes[i] << 16) | (bytes[i + 1] << 8) | bytes[i + 2];
        s += B64_CHARS[(n >>> 18) & 63]
          + B64_CHARS[(n >>> 12) & 63]
          + B64_CHARS[(n >>> 6) & 63]
          + B64_CHARS[n & 63];
      }
      if (i < end) {
        const b0 = bytes[i];
        const b1 = i + 1 < end ? bytes[i + 1] : 0;
        const n = (b0 << 16) | (b1 << 8);
        s += B64_CHARS[(n >>> 18) & 63]
          + B64_CHARS[(n >>> 12) & 63]
          + (i + 1 < end ? B64_CHARS[(n >>> 6) & 63] : '=')
          + '=';
      }
      chunks.push(s);
    }
    return chunks.join('');
  }

  // --- DOMMatrixReadOnly / DOMMatrix (2D + 4x4 layout) ---
  function identity16() {
    return new Float64Array([
      1, 0, 0, 0,
      0, 1, 0, 0,
      0, 0, 1, 0,
      0, 0, 0, 1,
    ]);
  }

  function multiply16(a, b) {
    const out = new Float64Array(16);
    for (let col = 0; col < 4; col++) {
      for (let row = 0; row < 4; row++) {
        out[col * 4 + row] =
          a[0 * 4 + row] * b[col * 4 + 0] +
          a[1 * 4 + row] * b[col * 4 + 1] +
          a[2 * 4 + row] * b[col * 4 + 2] +
          a[3 * 4 + row] * b[col * 4 + 3];
      }
    }
    return out;
  }

  function initMatrixArray(init) {
    const m = identity16();
    let is2D = true;
    if (init === undefined || init === null) return { m, is2D };
    if (typeof init === 'string') {
      const s = init.trim();
      if (!s || s === 'none') return { m, is2D };
      const fnRe = /([a-zA-Z0-9]+)\s*\(([^)]*)\)/g;
      let cur = m;
      let match;
      while ((match = fnRe.exec(s)) !== null) {
        const fn = match[1].toLowerCase();
        const nums = match[2]
          .split(/[\s,]+/)
          .filter(Boolean)
          .map((t) => parseFloat(t));
        if (fn === 'matrix' && nums.length === 6 && nums.every(Number.isFinite)) {
          const step = identity16();
          step[0] = nums[0]; step[1] = nums[1];
          step[4] = nums[2]; step[5] = nums[3];
          step[12] = nums[4]; step[13] = nums[5];
          cur = multiply16(cur, step);
        } else if (fn === 'translate' && nums.length >= 1) {
          const step = identity16();
          step[12] = nums[0] || 0;
          step[13] = nums[1] || 0;
          cur = multiply16(cur, step);
        } else if (fn === 'scale' && nums.length >= 1) {
          const step = identity16();
          step[0] = nums[0];
          step[5] = nums.length >= 2 ? nums[1] : nums[0];
          cur = multiply16(cur, step);
        } else if (fn === 'rotate' && nums.length >= 1) {
          const raw = match[2].trim().toLowerCase();
          let rad = nums[0];
          if (raw.endsWith('deg')) rad = (nums[0] * Math.PI) / 180;
          else if (raw.endsWith('grad')) rad = (nums[0] * Math.PI) / 200;
          else if (raw.endsWith('turn')) rad = nums[0] * Math.PI * 2;
          else rad = (nums[0] * Math.PI) / 180;
          const c = Math.cos(rad);
          const sn = Math.sin(rad);
          const step = identity16();
          step[0] = c; step[1] = sn;
          step[4] = -sn; step[5] = c;
          cur = multiply16(cur, step);
        }
      }
      return { m: cur, is2D };
    }
    if (Array.isArray(init) || ArrayBuffer.isView(init)) {
      if (init.length === 6) {
        m[0] = Number(init[0]); m[1] = Number(init[1]);
        m[4] = Number(init[2]); m[5] = Number(init[3]);
        m[12] = Number(init[4]); m[13] = Number(init[5]);
        return { m, is2D: true };
      }
      if (init.length === 16) {
        for (let i = 0; i < 16; i++) m[i] = Number(init[i]);
        is2D = m[2] === 0 && m[3] === 0 && m[6] === 0 && m[7] === 0 &&
          m[8] === 0 && m[9] === 0 && m[10] === 1 && m[11] === 0 &&
          m[14] === 0 && m[15] === 1;
        return { m, is2D };
      }
      throw new TypeError('DOMMatrix sequence initializer must have length 6 or 16');
    }
    if (typeof init === 'object') {
      if (init._m instanceof Float64Array) {
        return { m: new Float64Array(init._m), is2D: Boolean(init._is2D) };
      }
      const has = (k) => init[k] !== undefined;
      const a = has('a') ? Number(init.a) : (has('m11') ? Number(init.m11) : 1);
      const b = has('b') ? Number(init.b) : (has('m12') ? Number(init.m12) : 0);
      const c = has('c') ? Number(init.c) : (has('m21') ? Number(init.m21) : 0);
      const d = has('d') ? Number(init.d) : (has('m22') ? Number(init.m22) : 1);
      const e = has('e') ? Number(init.e) : (has('m41') ? Number(init.m41) : 0);
      const f = has('f') ? Number(init.f) : (has('m42') ? Number(init.m42) : 0);
      m[0] = a; m[1] = b; m[4] = c; m[5] = d; m[12] = e; m[13] = f;
      if (has('m13')) m[2] = Number(init.m13);
      if (has('m14')) m[3] = Number(init.m14);
      if (has('m23')) m[6] = Number(init.m23);
      if (has('m24')) m[7] = Number(init.m24);
      if (has('m31')) m[8] = Number(init.m31);
      if (has('m32')) m[9] = Number(init.m32);
      if (has('m33')) m[10] = Number(init.m33);
      if (has('m34')) m[11] = Number(init.m34);
      if (has('m43')) m[14] = Number(init.m43);
      if (has('m44')) m[15] = Number(init.m44);
      is2D = has('is2D')
        ? Boolean(init.is2D)
        : (m[2] === 0 && m[3] === 0 && m[6] === 0 && m[7] === 0 &&
          m[8] === 0 && m[9] === 0 && m[10] === 1 && m[11] === 0 &&
          m[14] === 0 && m[15] === 1);
      return { m, is2D };
    }
    return { m, is2D };
  }

  class DOMMatrixReadOnly {
    constructor(init) {
      const { m, is2D } = initMatrixArray(init);
      this._m = m;
      this._is2D = is2D;
    }
    get a() { return this._m[0]; }
    get b() { return this._m[1]; }
    get c() { return this._m[4]; }
    get d() { return this._m[5]; }
    get e() { return this._m[12]; }
    get f() { return this._m[13]; }
    get m11() { return this._m[0]; }
    get m12() { return this._m[1]; }
    get m13() { return this._m[2]; }
    get m14() { return this._m[3]; }
    get m21() { return this._m[4]; }
    get m22() { return this._m[5]; }
    get m23() { return this._m[6]; }
    get m24() { return this._m[7]; }
    get m31() { return this._m[8]; }
    get m32() { return this._m[9]; }
    get m33() { return this._m[10]; }
    get m34() { return this._m[11]; }
    get m41() { return this._m[12]; }
    get m42() { return this._m[13]; }
    get m43() { return this._m[14]; }
    get m44() { return this._m[15]; }
    get is2D() { return this._is2D; }
    get isIdentity() {
      const m = this._m;
      return m[0] === 1 && m[1] === 0 && m[2] === 0 && m[3] === 0 &&
        m[4] === 0 && m[5] === 1 && m[6] === 0 && m[7] === 0 &&
        m[8] === 0 && m[9] === 0 && m[10] === 1 && m[11] === 0 &&
        m[12] === 0 && m[13] === 0 && m[14] === 0 && m[15] === 1;
    }
    translate(tx = 0, ty = 0, tz = 0) {
      return DOMMatrix.fromMatrix(this).translateSelf(tx, ty, tz);
    }
    scale(sx = 1, sy, sz = 1, ox = 0, oy = 0, oz = 0) {
      return DOMMatrix.fromMatrix(this).scaleSelf(sx, sy, sz, ox, oy, oz);
    }
    scaleNonUniform(sx = 1, sy = 1) {
      return DOMMatrix.fromMatrix(this).scaleSelf(sx, sy, 1);
    }
    rotate(rotX = 0, rotY, rotZ) {
      return DOMMatrix.fromMatrix(this).rotateSelf(rotX, rotY, rotZ);
    }
    rotateFromVector(x = 0, y = 0) {
      return DOMMatrix.fromMatrix(this).rotateFromVectorSelf(x, y);
    }
    skewX(sx = 0) {
      return DOMMatrix.fromMatrix(this).skewXSelf(sx);
    }
    skewY(sy = 0) {
      return DOMMatrix.fromMatrix(this).skewYSelf(sy);
    }
    multiply(other) {
      return DOMMatrix.fromMatrix(this).multiplySelf(other);
    }
    flipX() {
      return DOMMatrix.fromMatrix(this).scaleSelf(-1, 1, 1);
    }
    flipY() {
      return DOMMatrix.fromMatrix(this).scaleSelf(1, -1, 1);
    }
    inverse() {
      return DOMMatrix.fromMatrix(this).invertSelf();
    }
    transformPoint(pt = {}) {
      const x = pt.x !== undefined ? Number(pt.x) : 0;
      const y = pt.y !== undefined ? Number(pt.y) : 0;
      const z = pt.z !== undefined ? Number(pt.z) : 0;
      const w = pt.w !== undefined ? Number(pt.w) : 1;
      const m = this._m;
      return {
        x: x * m[0] + y * m[4] + z * m[8] + w * m[12],
        y: x * m[1] + y * m[5] + z * m[9] + w * m[13],
        z: x * m[2] + y * m[6] + z * m[10] + w * m[14],
        w: x * m[3] + y * m[7] + z * m[11] + w * m[15],
      };
    }
    toFloat32Array() { return new Float32Array(this._m); }
    toFloat64Array() { return new Float64Array(this._m); }
    toJSON() {
      return {
        a: this.a, b: this.b, c: this.c, d: this.d, e: this.e, f: this.f,
        m11: this.m11, m12: this.m12, m13: this.m13, m14: this.m14,
        m21: this.m21, m22: this.m22, m23: this.m23, m24: this.m24,
        m31: this.m31, m32: this.m32, m33: this.m33, m34: this.m34,
        m41: this.m41, m42: this.m42, m43: this.m43, m44: this.m44,
        is2D: this._is2D,
        isIdentity: this.isIdentity,
      };
    }
    toString() {
      if (this._is2D) {
        return `matrix(${this.a}, ${this.b}, ${this.c}, ${this.d}, ${this.e}, ${this.f})`;
      }
      return `matrix3d(${Array.from(this._m).join(', ')})`;
    }
    static fromMatrix(other) {
      return new this(other);
    }
    static fromFloat32Array(arr) {
      return new this(arr);
    }
    static fromFloat64Array(arr) {
      return new this(arr);
    }
  }

  class DOMMatrix extends DOMMatrixReadOnly {
    set a(v) { this._m[0] = Number(v); }
    get a() { return this._m[0]; }
    set b(v) { this._m[1] = Number(v); }
    get b() { return this._m[1]; }
    set c(v) { this._m[4] = Number(v); }
    get c() { return this._m[4]; }
    set d(v) { this._m[5] = Number(v); }
    get d() { return this._m[5]; }
    set e(v) { this._m[12] = Number(v); }
    get e() { return this._m[12]; }
    set f(v) { this._m[13] = Number(v); }
    get f() { return this._m[13]; }
    set m11(v) { this._m[0] = Number(v); }
    get m11() { return this._m[0]; }
    set m12(v) { this._m[1] = Number(v); }
    get m12() { return this._m[1]; }
    set m13(v) { this._m[2] = Number(v); if (v !== 0) this._is2D = false; }
    get m13() { return this._m[2]; }
    set m14(v) { this._m[3] = Number(v); if (v !== 0) this._is2D = false; }
    get m14() { return this._m[3]; }
    set m21(v) { this._m[4] = Number(v); }
    get m21() { return this._m[4]; }
    set m22(v) { this._m[5] = Number(v); }
    get m22() { return this._m[5]; }
    set m23(v) { this._m[6] = Number(v); if (v !== 0) this._is2D = false; }
    get m23() { return this._m[6]; }
    set m24(v) { this._m[7] = Number(v); if (v !== 0) this._is2D = false; }
    get m24() { return this._m[7]; }
    set m31(v) { this._m[8] = Number(v); if (v !== 0) this._is2D = false; }
    get m31() { return this._m[8]; }
    set m32(v) { this._m[9] = Number(v); if (v !== 0) this._is2D = false; }
    get m32() { return this._m[9]; }
    set m33(v) { this._m[10] = Number(v); if (v !== 1) this._is2D = false; }
    get m33() { return this._m[10]; }
    set m34(v) { this._m[11] = Number(v); if (v !== 0) this._is2D = false; }
    get m34() { return this._m[11]; }
    set m41(v) { this._m[12] = Number(v); }
    get m41() { return this._m[12]; }
    set m42(v) { this._m[13] = Number(v); }
    get m42() { return this._m[13]; }
    set m43(v) { this._m[14] = Number(v); if (v !== 0) this._is2D = false; }
    get m43() { return this._m[14]; }
    set m44(v) { this._m[15] = Number(v); if (v !== 1) this._is2D = false; }
    get m44() { return this._m[15]; }

    multiplySelf(other) {
      const o = initMatrixArray(other);
      this._m = multiply16(this._m, o.m);
      if (!o.is2D) this._is2D = false;
      return this;
    }
    preMultiplySelf(other) {
      const o = initMatrixArray(other);
      this._m = multiply16(o.m, this._m);
      if (!o.is2D) this._is2D = false;
      return this;
    }
    translateSelf(tx = 0, ty = 0, tz = 0) {
      const t = identity16();
      t[12] = Number(tx); t[13] = Number(ty); t[14] = Number(tz);
      this._m = multiply16(this._m, t);
      if (tz !== 0) this._is2D = false;
      return this;
    }
    scaleSelf(sx = 1, sy, sz = 1, ox = 0, oy = 0, oz = 0) {
      const syVal = sy === undefined ? Number(sx) : Number(sy);
      if (ox || oy || oz) this.translateSelf(ox, oy, oz);
      const s = identity16();
      s[0] = Number(sx); s[5] = syVal; s[10] = Number(sz);
      this._m = multiply16(this._m, s);
      if (sz !== 1 || oz !== 0) this._is2D = false;
      if (ox || oy || oz) this.translateSelf(-ox, -oy, -oz);
      return this;
    }
    rotateSelf(rotX = 0, rotY, rotZ) {
      let deg = Number(rotX);
      if (rotY !== undefined || rotZ !== undefined) {
        deg = rotZ !== undefined ? Number(rotZ) : 0;
      }
      const rad = (deg * Math.PI) / 180;
      const c = Math.cos(rad);
      const sn = Math.sin(rad);
      const r = identity16();
      r[0] = c; r[1] = sn; r[4] = -sn; r[5] = c;
      this._m = multiply16(this._m, r);
      return this;
    }
    rotateFromVectorSelf(x = 0, y = 0) {
      const deg = (Math.atan2(Number(y), Number(x)) * 180) / Math.PI;
      return this.rotateSelf(deg);
    }
    skewXSelf(sx = 0) {
      const k = identity16();
      k[4] = Math.tan((Number(sx) * Math.PI) / 180);
      this._m = multiply16(this._m, k);
      return this;
    }
    skewYSelf(sy = 0) {
      const k = identity16();
      k[1] = Math.tan((Number(sy) * Math.PI) / 180);
      this._m = multiply16(this._m, k);
      return this;
    }
    invertSelf() {
      const m = this._m;
      if (this._is2D) {
        const a = m[0], b = m[1], c = m[4], d = m[5], e = m[12], f = m[13];
        const det = a * d - b * c;
        if (!Number.isFinite(det) || det === 0) {
          m.fill(NaN);
          return this;
        }
        const inv = 1 / det;
        m[0] = d * inv;
        m[1] = -b * inv;
        m[4] = -c * inv;
        m[5] = a * inv;
        m[12] = (c * f - d * e) * inv;
        m[13] = (b * e - a * f) * inv;
        return this;
      }
      // 4x4 Gauss-Jordan inverse
      const aug = new Float64Array(32);
      for (let r = 0; r < 4; r++) {
        for (let c = 0; c < 4; c++) aug[r * 8 + c] = m[c * 4 + r];
        aug[r * 8 + 4 + r] = 1;
      }
      for (let i = 0; i < 4; i++) {
        let piv = i;
        for (let r = i + 1; r < 4; r++) {
          if (Math.abs(aug[r * 8 + i]) > Math.abs(aug[piv * 8 + i])) piv = r;
        }
        if (Math.abs(aug[piv * 8 + i]) < 1e-12) {
          m.fill(NaN);
          return this;
        }
        if (piv !== i) {
          for (let c = 0; c < 8; c++) {
            const tmp = aug[i * 8 + c];
            aug[i * 8 + c] = aug[piv * 8 + c];
            aug[piv * 8 + c] = tmp;
          }
        }
        const div = aug[i * 8 + i];
        for (let c = 0; c < 8; c++) aug[i * 8 + c] /= div;
        for (let r = 0; r < 4; r++) {
          if (r === i) continue;
          const factor = aug[r * 8 + i];
          for (let c = 0; c < 8; c++) aug[r * 8 + c] -= factor * aug[i * 8 + c];
        }
      }
      for (let r = 0; r < 4; r++) {
        for (let c = 0; c < 4; c++) m[c * 4 + r] = aug[r * 8 + 4 + c];
      }
      return this;
    }
    setMatrixValue(str) {
      const { m, is2D } = initMatrixArray(String(str));
      this._m = m;
      this._is2D = is2D;
      return this;
    }
  }

  define('DOMMatrixReadOnly', DOMMatrixReadOnly);
  define('DOMMatrix', DOMMatrix);

  function extractMatrix2D(init) {
    if (!init || typeof init !== 'object') return [1, 0, 0, 1, 0, 0];
    const a = init.a !== undefined ? Number(init.a) : (init.m11 !== undefined ? Number(init.m11) : 1);
    const b = init.b !== undefined ? Number(init.b) : (init.m12 !== undefined ? Number(init.m12) : 0);
    const c = init.c !== undefined ? Number(init.c) : (init.m21 !== undefined ? Number(init.m21) : 0);
    const d = init.d !== undefined ? Number(init.d) : (init.m22 !== undefined ? Number(init.m22) : 1);
    const e = init.e !== undefined ? Number(init.e) : (init.m41 !== undefined ? Number(init.m41) : 0);
    const f = init.f !== undefined ? Number(init.f) : (init.m42 !== undefined ? Number(init.m42) : 0);
    return [a, b, c, d, e, f];
  }

  function isUint8ClampedArray(v) {
    return v instanceof Uint8ClampedArray || Object.prototype.toString.call(v) === '[object Uint8ClampedArray]';
  }

  // --- ImageData ---
  class ImageData {
    constructor(a, b, c) {
      if (isUint8ClampedArray(a)) {
        const sw = Number(b) >>> 0;
        if (sw === 0 || a.byteLength % 4 !== 0) {
          throw makeDOMException('The source data byte length is not a multiple of 4 or width is 0.', 'IndexSizeError');
        }
        const pixels = a.byteLength / 4;
        if (pixels % sw !== 0) {
          throw makeDOMException('The source data length is not a multiple of (4 * width).', 'IndexSizeError');
        }
        const computedH = pixels / sw;
        const sh = (c !== undefined && typeof c !== 'object') ? (Number(c) >>> 0) : computedH;
        if (sh === 0 || sh !== computedH) {
          throw makeDOMException('The source data height does not match the array length.', 'IndexSizeError');
        }
        this._data = a;
        this._width = sw;
        this._height = sh;
      } else {
        if (arguments.length < 2) {
          throw new TypeError("Failed to construct 'ImageData': 2 arguments required.");
        }
        const sw = Math.trunc(Number(a));
        const sh = Math.trunc(Number(b));
        if (!Number.isFinite(sw) || !Number.isFinite(sh) || sw <= 0 || sh <= 0) {
          throw makeDOMException('The source width or height is zero or negative.', 'IndexSizeError');
        }
        this._width = sw;
        this._height = sh;
        this._data = new Uint8ClampedArray(sw * sh * 4);
      }
      this._colorSpace = 'srgb';
    }
    get width() { return this._width; }
    get height() { return this._height; }
    get data() { return this._data; }
    get colorSpace() { return this._colorSpace; }
  }
  define('ImageData', ImageData);

  // --- TextMetrics ---
  class TextMetrics {
    constructor(raw = {}) {
      this.width = Number(raw.width) || 0;
      this.actualBoundingBoxLeft = Number(raw.actualBoundingBoxLeft) || 0;
      this.actualBoundingBoxRight = Number(raw.actualBoundingBoxRight) || 0;
      this.fontBoundingBoxAscent = Number(raw.fontBoundingBoxAscent) || 0;
      this.fontBoundingBoxDescent = Number(raw.fontBoundingBoxDescent) || 0;
      this.actualBoundingBoxAscent = Number(raw.actualBoundingBoxAscent) || 0;
      this.actualBoundingBoxDescent = Number(raw.actualBoundingBoxDescent) || 0;
      this.emHeightAscent = Number(raw.emHeightAscent) || 0;
      this.emHeightDescent = Number(raw.emHeightDescent) || 0;
      this.hangingBaseline = Number(raw.hangingBaseline) || 0;
      this.alphabeticBaseline = Number(raw.alphabeticBaseline) || 0;
      this.ideographicBaseline = Number(raw.ideographicBaseline) || 0;
    }
  }
  define('TextMetrics', TextMetrics);

  // --- CanvasGradient ---
  class CanvasGradient {
    constructor(nodeId, gradId) {
      this._nodeId = nodeId;
      this._id = gradId;
    }
    addColorStop(offset, color) {
      const off = Number(offset);
      if (!Number.isFinite(off) || off < 0 || off > 1) {
        throw makeDOMException('The provided value is outside the range (0.0, 1.0).', 'IndexSizeError');
      }
      try {
        native().canvas_cmd(this._nodeId, 'gradientAddStop', this._id, off, String(color));
      } catch (e) {
        rethrowNative(e);
      }
    }
  }
  define('CanvasGradient', CanvasGradient);

  // --- CanvasPattern ---
  class CanvasPattern {
    constructor(nodeId, patId) {
      this._nodeId = nodeId;
      this._id = patId;
    }
    setTransform(matrix) {
      const m = extractMatrix2D(matrix);
      native().canvas_cmd(this._nodeId, 'patternSetTransform', this._id, m[0], m[1], m[2], m[3], m[4], m[5]);
    }
  }
  define('CanvasPattern', CanvasPattern);

  // --- roundRect radii normalization per HTML spec ---
  function normalizeRoundRectRadii(radii) {
    let list;
    if (radii === undefined) {
      list = [0];
    } else if (Array.isArray(radii)) {
      list = radii;
    } else if (typeof radii === 'object' && radii !== null && typeof radii[Symbol.iterator] === 'function') {
      list = Array.from(radii);
    } else {
      list = [radii];
    }
    if (list.length === 0 || list.length > 4) {
      throw new RangeError(`roundRect radii list must contain between 1 and 4 items (got ${list.length}).`);
    }
    const parsed = [];
    for (let i = 0; i < list.length; i++) {
      const item = list[i];
      let rx, ry;
      if (typeof item === 'object' && item !== null) {
        rx = item.x !== undefined ? Number(item.x) : 0;
        ry = item.y !== undefined ? Number(item.y) : 0;
      } else {
        rx = Number(item);
        ry = rx;
      }
      if (!Number.isFinite(rx) || !Number.isFinite(ry)) {
        return null; // Spec: non-finite radius causes roundRect to abort without throwing.
      }
      if (rx < 0 || ry < 0) {
        throw new RangeError('roundRect radius cannot be negative.');
      }
      parsed.push([rx, ry]);
    }
    let ul, ur, lr, ll;
    if (parsed.length === 1) {
      ul = ur = lr = ll = parsed[0];
    } else if (parsed.length === 2) {
      ul = lr = parsed[0];
      ur = ll = parsed[1];
    } else if (parsed.length === 3) {
      ul = parsed[0];
      ur = ll = parsed[1];
      lr = parsed[2];
    } else {
      [ul, ur, lr, ll] = parsed;
    }
    return [ul[0], ul[1], ur[0], ur[1], lr[0], lr[1], ll[0], ll[1]];
  }

  // --- Path2D ---
  class Path2D {
    constructor(arg) {
      const n = native();
      if (arg instanceof Path2D) {
        this._id = n.canvas_path('new', arg._id);
      } else if (arg !== undefined) {
        this._id = n.canvas_path('new', String(arg));
      } else {
        this._id = n.canvas_path('new');
      }
    }
    addPath(path, transform) {
      if (!(path instanceof Path2D)) {
        throw new TypeError("Failed to execute 'addPath' on 'Path2D': parameter 1 is not of type 'Path2D'.");
      }
      if (transform !== undefined && transform !== null) {
        const m = extractMatrix2D(transform);
        native().canvas_path('addPath', this._id, path._id, m[0], m[1], m[2], m[3], m[4], m[5]);
      } else {
        native().canvas_path('addPath', this._id, path._id);
      }
    }
    closePath() { native().canvas_path('closePath', this._id); }
    moveTo(x, y) { native().canvas_path('moveTo', this._id, Number(x), Number(y)); }
    lineTo(x, y) { native().canvas_path('lineTo', this._id, Number(x), Number(y)); }
    quadraticCurveTo(cpx, cpy, x, y) {
      native().canvas_path('quadraticCurveTo', this._id, Number(cpx), Number(cpy), Number(x), Number(y));
    }
    bezierCurveTo(cp1x, cp1y, cp2x, cp2y, x, y) {
      native().canvas_path(
        'bezierCurveTo', this._id,
        Number(cp1x), Number(cp1y), Number(cp2x), Number(cp2y), Number(x), Number(y)
      );
    }
    rect(x, y, w, h) {
      native().canvas_path('rect', this._id, Number(x), Number(y), Number(w), Number(h));
    }
    roundRect(x, y, w, h, radii = 0) {
      const r = normalizeRoundRectRadii(radii);
      if (r === null) return;
      native().canvas_path(
        'roundRect', this._id,
        Number(x), Number(y), Number(w), Number(h),
        r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]
      );
    }
    arc(x, y, radius, startAngle, endAngle, counterclockwise = false) {
      try {
        native().canvas_path(
          'arc', this._id,
          Number(x), Number(y), Number(radius), Number(startAngle), Number(endAngle), Boolean(counterclockwise)
        );
      } catch (e) { rethrowNative(e); }
    }
    arcTo(x1, y1, x2, y2, radius) {
      try {
        native().canvas_path(
          'arcTo', this._id,
          Number(x1), Number(y1), Number(x2), Number(y2), Number(radius)
        );
      } catch (e) { rethrowNative(e); }
    }
    ellipse(x, y, radiusX, radiusY, rotation, startAngle, endAngle, counterclockwise = false) {
      try {
        native().canvas_path(
          'ellipse', this._id,
          Number(x), Number(y), Number(radiusX), Number(radiusY),
          Number(rotation), Number(startAngle), Number(endAngle), Boolean(counterclockwise)
        );
      } catch (e) { rethrowNative(e); }
    }
  }
  define('Path2D', Path2D);

  // --- Default JS-side state mirror (keeps getters fast & preserves Gradient/Pattern refs across save/restore) ---
  function defaultJsState() {
    return {
      fillStyle: '#000000',
      strokeStyle: '#000000',
      globalAlpha: 1,
      globalCompositeOperation: 'source-over',
      imageSmoothingEnabled: true,
      imageSmoothingQuality: 'low',
      lineWidth: 1,
      lineCap: 'butt',
      lineJoin: 'miter',
      miterLimit: 10,
      lineDash: [],
      lineDashOffset: 0,
      shadowBlur: 0,
      shadowColor: 'rgba(0, 0, 0, 0)',
      shadowOffsetX: 0,
      shadowOffsetY: 0,
      font: '10px sans-serif',
      textAlign: 'start',
      textBaseline: 'alphabetic',
      direction: 'ltr',
      letterSpacing: '0px',
      wordSpacing: '0px',
      fontKerning: 'auto',
      fontStretch: 'normal',
      fontVariantCaps: 'normal',
      textRendering: 'auto',
      filter: 'none',
    };
  }

  function cloneJsState(s) {
    return Object.assign({}, s, { lineDash: s.lineDash.slice() });
  }

  function resolveImageSource(source) {
    if (source instanceof win.HTMLCanvasElement) {
      const srcId = I.id(source);
      if (srcId === null) return null;
      return { kind: 'canvas', nodeId: srcId, blobBytes: null };
    }
    if (source instanceof win.HTMLImageElement) {
      const srcId = I.id(source);
      if (srcId === null) return null;
      let blobBytes = null;
      const rawSrc = source.getAttribute('src') || '';
      if (rawSrc.startsWith('blob:') && I.blobUrls && typeof I.blobBytes === 'function') {
        const blob = I.blobUrls.get(rawSrc);
        if (blob) blobBytes = I.blobBytes(blob);
      }
      return { kind: 'img', nodeId: srcId, blobBytes };
    }
    return null;
  }

  // --- CanvasRenderingContext2D ---
  class CanvasRenderingContext2D {
    constructor(canvas, nodeId, options) {
      this._canvas = canvas;
      this._nodeId = nodeId;
      this._options = options && typeof options === 'object' ? options : {};
      this._lastW = canvas.width;
      this._lastH = canvas.height;
      this._state = defaultJsState();
      this._stack = [];
    }

    _syncSize() {
      const w = this._canvas.width;
      const h = this._canvas.height;
      if (w !== this._lastW || h !== this._lastH) {
        this._lastW = w;
        this._lastH = h;
        this._resetJsState();
      }
    }

    _resetJsState() {
      this._state = defaultJsState();
      this._stack.length = 0;
    }

    get canvas() { return this._canvas; }

    getContextAttributes() {
      return {
        alpha: this._options.alpha === undefined ? true : Boolean(this._options.alpha),
        colorSpace: 'srgb',
        desynchronized: Boolean(this._options.desynchronized),
        willReadFrequently: Boolean(this._options.willReadFrequently),
      };
    }

    isContextLost() { return false; }

    // State stack
    save() {
      this._syncSize();
      if (this._stack.length < 512) {
        this._stack.push(cloneJsState(this._state));
      }
      native().canvas_cmd(this._nodeId, 'save');
    }
    restore() {
      this._syncSize();
      if (this._stack.length > 0) {
        this._state = this._stack.pop();
      }
      native().canvas_cmd(this._nodeId, 'restore');
    }
    reset() {
      this._lastW = this._canvas.width;
      this._lastH = this._canvas.height;
      this._resetJsState();
      native().canvas_cmd(this._nodeId, 'reset');
    }

    // Transforms
    scale(x, y) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'scale', Number(x), Number(y));
    }
    rotate(angle) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'rotate', Number(angle));
    }
    translate(x, y) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'translate', Number(x), Number(y));
    }
    transform(a, b, c, d, e, f) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'transform', Number(a), Number(b), Number(c), Number(d), Number(e), Number(f));
    }
    setTransform(a, b, c, d, e, f) {
      this._syncSize();
      if (arguments.length === 0) {
        native().canvas_cmd(this._nodeId, 'resetTransform');
        return;
      }
      if (arguments.length === 1 && typeof a === 'object' && a !== null) {
        const m = extractMatrix2D(a);
        native().canvas_cmd(this._nodeId, 'setTransform', m[0], m[1], m[2], m[3], m[4], m[5]);
        return;
      }
      native().canvas_cmd(this._nodeId, 'setTransform', Number(a), Number(b), Number(c), Number(d), Number(e), Number(f));
    }
    resetTransform() {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'resetTransform');
    }
    getTransform() {
      this._syncSize();
      const arr = native().canvas_cmd(this._nodeId, 'getTransform');
      return new DOMMatrix(Array.isArray(arr) ? arr : [1, 0, 0, 1, 0, 0]);
    }

    // Compositing
    get globalAlpha() { this._syncSize(); return this._state.globalAlpha; }
    set globalAlpha(v) {
      this._syncSize();
      const n = Number(v);
      if (Number.isFinite(n) && n >= 0 && n <= 1) {
        this._state.globalAlpha = n;
        native().canvas_cmd(this._nodeId, 'setGlobalAlpha', n);
      }
    }

    get globalCompositeOperation() { this._syncSize(); return this._state.globalCompositeOperation; }
    set globalCompositeOperation(v) {
      this._syncSize();
      const s = String(v);
      if (native().canvas_cmd(this._nodeId, 'setComposite', s)) {
        this._state.globalCompositeOperation = s;
      }
    }

    // Image smoothing
    get imageSmoothingEnabled() { this._syncSize(); return this._state.imageSmoothingEnabled; }
    set imageSmoothingEnabled(v) {
      this._syncSize();
      const b = Boolean(v);
      this._state.imageSmoothingEnabled = b;
      native().canvas_cmd(this._nodeId, 'setImageSmoothing', b);
    }

    get imageSmoothingQuality() { this._syncSize(); return this._state.imageSmoothingQuality; }
    set imageSmoothingQuality(v) {
      this._syncSize();
      const s = String(v);
      if (s === 'low' || s === 'medium' || s === 'high') {
        this._state.imageSmoothingQuality = s;
        native().canvas_cmd(this._nodeId, 'setImageSmoothingQuality', s);
      }
    }

    // Fill & stroke styles
    get fillStyle() { this._syncSize(); return this._state.fillStyle; }
    set fillStyle(v) {
      this._syncSize();
      if (v instanceof CanvasGradient) {
        this._state.fillStyle = v;
        native().canvas_cmd(this._nodeId, 'setFillGradient', v._id);
      } else if (v instanceof CanvasPattern) {
        this._state.fillStyle = v;
        native().canvas_cmd(this._nodeId, 'setFillPattern', v._id);
      } else if (typeof v === 'string' || (v !== null && v !== undefined && typeof v !== 'object')) {
        const res = native().canvas_cmd(this._nodeId, 'setFillColor', String(v));
        if (typeof res === 'string') this._state.fillStyle = res;
      }
    }

    get strokeStyle() { this._syncSize(); return this._state.strokeStyle; }
    set strokeStyle(v) {
      this._syncSize();
      if (v instanceof CanvasGradient) {
        this._state.strokeStyle = v;
        native().canvas_cmd(this._nodeId, 'setStrokeGradient', v._id);
      } else if (v instanceof CanvasPattern) {
        this._state.strokeStyle = v;
        native().canvas_cmd(this._nodeId, 'setStrokePattern', v._id);
      } else if (typeof v === 'string' || (v !== null && v !== undefined && typeof v !== 'object')) {
        const res = native().canvas_cmd(this._nodeId, 'setStrokeColor', String(v));
        if (typeof res === 'string') this._state.strokeStyle = res;
      }
    }

    createLinearGradient(x0, y0, x1, y1) {
      const a = [Number(x0), Number(y0), Number(x1), Number(y1)];
      if (!a.every(Number.isFinite)) {
        throw new TypeError("Failed to execute 'createLinearGradient': non-finite coordinate.");
      }
      const id = native().canvas_cmd(this._nodeId, 'createLinearGradient', a[0], a[1], a[2], a[3]);
      return new CanvasGradient(this._nodeId, id);
    }

    createRadialGradient(x0, y0, r0, x1, y1, r1) {
      const a = [Number(x0), Number(y0), Number(r0), Number(x1), Number(y1), Number(r1)];
      if (!a.every(Number.isFinite)) {
        throw new TypeError("Failed to execute 'createRadialGradient': non-finite parameter.");
      }
      if (a[2] < 0 || a[5] < 0) {
        throw makeDOMException('The r0 or r1 provided is less than 0.', 'IndexSizeError');
      }
      const id = native().canvas_cmd(this._nodeId, 'createRadialGradient', a[0], a[1], a[2], a[3], a[4], a[5]);
      return new CanvasGradient(this._nodeId, id);
    }

    createConicGradient(startAngle, x, y) {
      const a = [Number(startAngle), Number(x), Number(y)];
      if (!a.every(Number.isFinite)) {
        throw new TypeError("Failed to execute 'createConicGradient': non-finite parameter.");
      }
      const id = native().canvas_cmd(this._nodeId, 'createConicGradient', a[0], a[1], a[2]);
      return new CanvasGradient(this._nodeId, id);
    }

    createPattern(image, repetition) {
      const src = resolveImageSource(image);
      if (!src) {
        throw new TypeError("Failed to execute 'createPattern': invalid CanvasImageSource.");
      }
      const rep = repetition === null || repetition === undefined ? 'repeat' : String(repetition);
      let pid;
      try {
        pid = native().canvas_create_pattern(this._nodeId, src.kind, src.nodeId, rep, src.blobBytes);
      } catch (e) {
        rethrowNative(e);
      }
      if (pid === null || pid === undefined) return null;
      return new CanvasPattern(this._nodeId, pid);
    }

    // Shadows
    get shadowBlur() { this._syncSize(); return this._state.shadowBlur; }
    set shadowBlur(v) {
      this._syncSize();
      const n = Number(v);
      if (Number.isFinite(n) && n >= 0) {
        this._state.shadowBlur = n;
        native().canvas_cmd(this._nodeId, 'setShadowBlur', n);
      }
    }

    get shadowOffsetX() { this._syncSize(); return this._state.shadowOffsetX; }
    set shadowOffsetX(v) {
      this._syncSize();
      const n = Number(v);
      if (Number.isFinite(n)) {
        this._state.shadowOffsetX = n;
        native().canvas_cmd(this._nodeId, 'setShadowOffsetX', n);
      }
    }

    get shadowOffsetY() { this._syncSize(); return this._state.shadowOffsetY; }
    set shadowOffsetY(v) {
      this._syncSize();
      const n = Number(v);
      if (Number.isFinite(n)) {
        this._state.shadowOffsetY = n;
        native().canvas_cmd(this._nodeId, 'setShadowOffsetY', n);
      }
    }

    get shadowColor() { this._syncSize(); return this._state.shadowColor; }
    set shadowColor(v) {
      this._syncSize();
      const res = native().canvas_cmd(this._nodeId, 'setShadowColor', String(v));
      if (typeof res === 'string') this._state.shadowColor = res;
    }

    // Line styles
    get lineWidth() { this._syncSize(); return this._state.lineWidth; }
    set lineWidth(v) {
      this._syncSize();
      const n = Number(v);
      if (Number.isFinite(n) && n > 0) {
        this._state.lineWidth = n;
        native().canvas_cmd(this._nodeId, 'setLineWidth', n);
      }
    }

    get lineCap() { this._syncSize(); return this._state.lineCap; }
    set lineCap(v) {
      this._syncSize();
      const s = String(v);
      if (native().canvas_cmd(this._nodeId, 'setLineCap', s)) {
        this._state.lineCap = s;
      }
    }

    get lineJoin() { this._syncSize(); return this._state.lineJoin; }
    set lineJoin(v) {
      this._syncSize();
      const s = String(v);
      if (native().canvas_cmd(this._nodeId, 'setLineJoin', s)) {
        this._state.lineJoin = s;
      }
    }

    get miterLimit() { this._syncSize(); return this._state.miterLimit; }
    set miterLimit(v) {
      this._syncSize();
      const n = Number(v);
      if (Number.isFinite(n) && n > 0) {
        this._state.miterLimit = n;
        native().canvas_cmd(this._nodeId, 'setMiterLimit', n);
      }
    }

    setLineDash(segments) {
      this._syncSize();
      if (!segments || typeof segments[Symbol.iterator] !== 'function') {
        throw new TypeError("Failed to execute 'setLineDash': parameter 1 is not iterable.");
      }
      const list = [];
      for (const item of segments) {
        const n = Number(item);
        if (!Number.isFinite(n) || n < 0) return;
        list.push(n);
      }
      const normalized = list.length % 2 === 1 ? list.concat(list) : list;
      this._state.lineDash = normalized;
      native().canvas_cmd(this._nodeId, 'setLineDash', normalized);
    }

    getLineDash() {
      this._syncSize();
      return this._state.lineDash.slice();
    }

    get lineDashOffset() { this._syncSize(); return this._state.lineDashOffset; }
    set lineDashOffset(v) {
      this._syncSize();
      const n = Number(v);
      if (Number.isFinite(n)) {
        this._state.lineDashOffset = n;
        native().canvas_cmd(this._nodeId, 'setLineDashOffset', n);
      }
    }

    // Text styles
    get font() { this._syncSize(); return this._state.font; }
    set font(v) {
      this._syncSize();
      const res = native().canvas_cmd(this._nodeId, 'setFont', String(v));
      if (typeof res === 'string') this._state.font = res;
    }

    get textAlign() { this._syncSize(); return this._state.textAlign; }
    set textAlign(v) {
      this._syncSize();
      const s = String(v);
      if (native().canvas_cmd(this._nodeId, 'setTextAlign', s)) {
        this._state.textAlign = s;
      }
    }

    get textBaseline() { this._syncSize(); return this._state.textBaseline; }
    set textBaseline(v) {
      this._syncSize();
      const s = String(v);
      if (native().canvas_cmd(this._nodeId, 'setTextBaseline', s)) {
        this._state.textBaseline = s;
      }
    }

    get direction() { this._syncSize(); return this._state.direction; }
    set direction(v) {
      this._syncSize();
      const s = String(v);
      if (native().canvas_cmd(this._nodeId, 'setDirection', s)) {
        this._state.direction = s;
      }
    }

    get letterSpacing() { this._syncSize(); return this._state.letterSpacing; }
    set letterSpacing(v) { this._syncSize(); this._state.letterSpacing = String(v); }
    get wordSpacing() { this._syncSize(); return this._state.wordSpacing; }
    set wordSpacing(v) { this._syncSize(); this._state.wordSpacing = String(v); }
    get fontKerning() { this._syncSize(); return this._state.fontKerning; }
    set fontKerning(v) {
      this._syncSize();
      const s = String(v);
      if (s === 'auto' || s === 'normal' || s === 'none') this._state.fontKerning = s;
    }
    get fontStretch() { this._syncSize(); return this._state.fontStretch; }
    set fontStretch(v) { this._syncSize(); this._state.fontStretch = String(v); }
    get fontVariantCaps() { this._syncSize(); return this._state.fontVariantCaps; }
    set fontVariantCaps(v) { this._syncSize(); this._state.fontVariantCaps = String(v); }
    get textRendering() { this._syncSize(); return this._state.textRendering; }
    set textRendering(v) {
      this._syncSize();
      const s = String(v);
      if (s === 'auto' || s === 'optimizeSpeed' || s === 'optimizeLegibility' || s === 'geometricPrecision') {
        this._state.textRendering = s;
      }
    }
    get filter() { this._syncSize(); return this._state.filter; }
    set filter(v) { this._syncSize(); this._state.filter = String(v); }

    // Rects
    clearRect(x, y, w, h) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'clearRect', Number(x), Number(y), Number(w), Number(h));
    }
    fillRect(x, y, w, h) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'fillRect', Number(x), Number(y), Number(w), Number(h));
    }
    strokeRect(x, y, w, h) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'strokeRect', Number(x), Number(y), Number(w), Number(h));
    }

    // Paths
    beginPath() {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'beginPath');
    }
    closePath() {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'closePath');
    }
    moveTo(x, y) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'moveTo', Number(x), Number(y));
    }
    lineTo(x, y) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'lineTo', Number(x), Number(y));
    }
    quadraticCurveTo(cpx, cpy, x, y) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'quadraticCurveTo', Number(cpx), Number(cpy), Number(x), Number(y));
    }
    bezierCurveTo(cp1x, cp1y, cp2x, cp2y, x, y) {
      this._syncSize();
      native().canvas_cmd(
        this._nodeId, 'bezierCurveTo',
        Number(cp1x), Number(cp1y), Number(cp2x), Number(cp2y), Number(x), Number(y)
      );
    }
    rect(x, y, w, h) {
      this._syncSize();
      native().canvas_cmd(this._nodeId, 'rect', Number(x), Number(y), Number(w), Number(h));
    }
    roundRect(x, y, w, h, radii = 0) {
      this._syncSize();
      const r = normalizeRoundRectRadii(radii);
      if (r === null) return;
      native().canvas_cmd(
        this._nodeId, 'roundRect',
        Number(x), Number(y), Number(w), Number(h),
        r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]
      );
    }
    arc(x, y, radius, startAngle, endAngle, counterclockwise = false) {
      this._syncSize();
      try {
        native().canvas_cmd(
          this._nodeId, 'arc',
          Number(x), Number(y), Number(radius), Number(startAngle), Number(endAngle), Boolean(counterclockwise)
        );
      } catch (e) { rethrowNative(e); }
    }
    arcTo(x1, y1, x2, y2, radius) {
      this._syncSize();
      try {
        native().canvas_cmd(
          this._nodeId, 'arcTo',
          Number(x1), Number(y1), Number(x2), Number(y2), Number(radius)
        );
      } catch (e) { rethrowNative(e); }
    }
    ellipse(x, y, radiusX, radiusY, rotation, startAngle, endAngle, counterclockwise = false) {
      this._syncSize();
      try {
        native().canvas_cmd(
          this._nodeId, 'ellipse',
          Number(x), Number(y), Number(radiusX), Number(radiusY),
          Number(rotation), Number(startAngle), Number(endAngle), Boolean(counterclockwise)
        );
      } catch (e) { rethrowNative(e); }
    }

    fill(pathOrRule, rule) {
      this._syncSize();
      if (pathOrRule instanceof Path2D) {
        const fillRule = rule !== undefined ? String(rule) : 'nonzero';
        native().canvas_cmd(this._nodeId, 'fill', pathOrRule._id, fillRule);
      } else {
        const fillRule = pathOrRule !== undefined ? String(pathOrRule) : 'nonzero';
        native().canvas_cmd(this._nodeId, 'fill', null, fillRule);
      }
    }

    stroke(path) {
      this._syncSize();
      if (path instanceof Path2D) {
        native().canvas_cmd(this._nodeId, 'stroke', path._id);
      } else {
        native().canvas_cmd(this._nodeId, 'stroke', null);
      }
    }

    clip(pathOrRule, rule) {
      this._syncSize();
      if (pathOrRule instanceof Path2D) {
        const fillRule = rule !== undefined ? String(rule) : 'nonzero';
        native().canvas_cmd(this._nodeId, 'clip', pathOrRule._id, fillRule);
      } else {
        const fillRule = pathOrRule !== undefined ? String(pathOrRule) : 'nonzero';
        native().canvas_cmd(this._nodeId, 'clip', null, fillRule);
      }
    }

    isPointInPath(a, b, c, d) {
      this._syncSize();
      if (a instanceof Path2D) {
        const fillRule = d !== undefined ? String(d) : 'nonzero';
        return Boolean(native().canvas_cmd(this._nodeId, 'isPointInPath', a._id, Number(b), Number(c), fillRule));
      }
      const fillRule = c !== undefined ? String(c) : 'nonzero';
      return Boolean(native().canvas_cmd(this._nodeId, 'isPointInPath', null, Number(a), Number(b), fillRule));
    }

    isPointInStroke(a, b, c) {
      this._syncSize();
      if (a instanceof Path2D) {
        return Boolean(native().canvas_cmd(this._nodeId, 'isPointInStroke', a._id, Number(b), Number(c)));
      }
      return Boolean(native().canvas_cmd(this._nodeId, 'isPointInStroke', null, Number(a), Number(b)));
    }

    drawFocusIfNeeded() {}

    // Text
    fillText(text, x, y, maxWidth) {
      this._syncSize();
      if (maxWidth !== undefined) {
        native().canvas_cmd(this._nodeId, 'fillText', String(text), Number(x), Number(y), Number(maxWidth));
      } else {
        native().canvas_cmd(this._nodeId, 'fillText', String(text), Number(x), Number(y));
      }
    }

    strokeText(text, x, y, maxWidth) {
      this._syncSize();
      if (maxWidth !== undefined) {
        native().canvas_cmd(this._nodeId, 'strokeText', String(text), Number(x), Number(y), Number(maxWidth));
      } else {
        native().canvas_cmd(this._nodeId, 'strokeText', String(text), Number(x), Number(y));
      }
    }

    measureText(text) {
      this._syncSize();
      const raw = native().canvas_measure_text(this._nodeId, String(text));
      return new TextMetrics(raw || {});
    }

    // Images
    drawImage(image, ...coords) {
      this._syncSize();
      const src = resolveImageSource(image);
      if (!src) {
        throw new TypeError("Failed to execute 'drawImage': invalid CanvasImageSource.");
      }
      if (coords.length === 2) {
        native().canvas_draw_image(
          this._nodeId, src.kind, src.nodeId,
          false, 0, 0, 0, 0,
          Number(coords[0]), Number(coords[1]), null, null,
          src.blobBytes
        );
      } else if (coords.length === 4) {
        native().canvas_draw_image(
          this._nodeId, src.kind, src.nodeId,
          false, 0, 0, 0, 0,
          Number(coords[0]), Number(coords[1]), Number(coords[2]), Number(coords[3]),
          src.blobBytes
        );
      } else if (coords.length === 8) {
        native().canvas_draw_image(
          this._nodeId, src.kind, src.nodeId,
          true,
          Number(coords[0]), Number(coords[1]), Number(coords[2]), Number(coords[3]),
          Number(coords[4]), Number(coords[5]), Number(coords[6]), Number(coords[7]),
          src.blobBytes
        );
      } else {
        throw new TypeError(`Failed to execute 'drawImage': expected 3, 5, or 9 arguments, got ${coords.length + 1}.`);
      }
    }

    // Pixel manipulation
    createImageData(sw, sh) {
      if (sw instanceof ImageData) {
        return new ImageData(sw.width, sw.height);
      }
      const w = Math.abs(Math.trunc(Number(sw)));
      const h = Math.abs(Math.trunc(Number(sh)));
      if (!Number.isFinite(w) || !Number.isFinite(h) || w === 0 || h === 0) {
        throw makeDOMException('The source width or height is 0.', 'IndexSizeError');
      }
      return new ImageData(w, h);
    }

    getImageData(sx, sy, sw, sh) {
      this._syncSize();
      const x = Number(sx), y = Number(sy), w = Number(sw), h = Number(sh);
      if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(w) || !Number.isFinite(h)) {
        throw new TypeError("Failed to execute 'getImageData': non-finite argument.");
      }
      if (Math.trunc(w) === 0 || Math.trunc(h) === 0) {
        throw makeDOMException('The source width or height is 0.', 'IndexSizeError');
      }
      let res;
      try {
        res = native().canvas_get_image_data(this._nodeId, x, y, w, h);
      } catch (e) {
        rethrowNative(e);
      }
      const bytes = res && res.data ? res.data : new Uint8Array(0);
      const clamped = new Uint8ClampedArray(bytes.buffer, bytes.byteOffset, bytes.byteLength);
      return new ImageData(clamped, res.width, res.height);
    }

    putImageData(imageData, dx, dy, dirtyX, dirtyY, dirtyWidth, dirtyHeight) {
      this._syncSize();
      if (!(imageData instanceof ImageData)) {
        throw new TypeError("Failed to execute 'putImageData': parameter 1 is not of type 'ImageData'.");
      }
      const x = Number(dx), y = Number(dy);
      if (!Number.isFinite(x) || !Number.isFinite(y)) {
        throw new TypeError("Failed to execute 'putImageData': non-finite destination coordinate.");
      }
      if (arguments.length >= 7) {
        const ddx = Number(dirtyX), ddy = Number(dirtyY), ddw = Number(dirtyWidth), ddh = Number(dirtyHeight);
        if (!Number.isFinite(ddx) || !Number.isFinite(ddy) || !Number.isFinite(ddw) || !Number.isFinite(ddh)) {
          throw new TypeError("Failed to execute 'putImageData': non-finite dirty rect.");
        }
        native().canvas_put_image_data(
          this._nodeId, imageData.data, imageData.width, imageData.height,
          x, y, ddx, ddy, ddw, ddh
        );
      } else {
        native().canvas_put_image_data(
          this._nodeId, imageData.data, imageData.width, imageData.height,
          x, y
        );
      }
    }
  }
  define('CanvasRenderingContext2D', CanvasRenderingContext2D);

  // --- HTMLCanvasElement bridge ---
  const contexts = new WeakMap();

  function getContext(canvas, contextId, options) {
    if (String(contextId) !== '2d') {
      return null;
    }
    let ctx = contexts.get(canvas);
    if (ctx) return ctx;
    const nid = I.id(canvas);
    if (nid === null) return null;
    native().canvas_init(nid, canvas.width, canvas.height);
    ctx = new CanvasRenderingContext2D(canvas, nid, options);
    contexts.set(canvas, ctx);
    return ctx;
  }

  function onResize(canvas) {
    const ctx = contexts.get(canvas);
    if (!ctx) return;
    const nid = I.id(canvas);
    if (nid === null) return;
    native().canvas_reset(nid, canvas.width, canvas.height);
    ctx._lastW = canvas.width;
    ctx._lastH = canvas.height;
    ctx._resetJsState();
  }

  function encodeCanvas(canvas, type, quality) {
    if (canvas.width === 0 || canvas.height === 0) return null;
    const nid = I.id(canvas);
    if (nid === null) return null;
    const mime = type !== undefined && type !== null ? String(type) : 'image/png';
    const q = quality !== undefined && quality !== null ? Number(quality) : undefined;
    try {
      return native().canvas_encode(nid, mime, q);
    } catch (e) {
      rethrowNative(e);
    }
  }

  function toDataURL(canvas, type, quality) {
    const res = encodeCanvas(canvas, type, quality);
    if (!res || !res.bytes || res.bytes.length === 0) return 'data:,';
    return `data:${res.mime};base64,${bytesToBase64(res.bytes)}`;
  }

  function toBlob(canvas, callback, type, quality) {
    if (typeof callback !== 'function') {
      throw new TypeError("Failed to execute 'toBlob': parameter 1 is not of type 'Function'.");
    }
    const res = encodeCanvas(canvas, type, quality);
    let blob = null;
    if (res && res.bytes && res.bytes.length > 0 && typeof win.Blob === 'function') {
      blob = new win.Blob([res.bytes], { type: res.mime });
    }
    Promise.resolve().then(() => callback(blob));
  }

  if (I) {
    I.canvas = { getContext, onResize, toDataURL, toBlob };
  }
})();
