local bit = _G.bit or _G.require("bit")
local band, bor, bxor, lshift, rshift, tobit = bit.band, bit.bor, bit.bxor, bit.lshift, bit.rshift, bit.tobit
local floor, ceil, abs, sqrt, cos, sin, pi = math.floor, math.ceil, math.abs, math.sqrt, math.cos, math.sin, math.pi
local sbyte, ssub, sfind = string.byte, string.sub, string.find
local P32 = 4294967296
local INV53 = 1 / 9007199254740992

local function u32(x)
  return x < 0 and x + P32 or x
end

local function i64(n)
  local q = floor(n / P32)
  return tobit(n - q * P32), tobit(q)
end

local function add64(al, ah, bl, bh)
  local s = u32(al) + u32(bl)
  local c = s >= P32 and 1 or 0
  return tobit(s), tobit(u32(ah) + u32(bh) + c)
end

local function mul64(al, ah, bl, bh)
  local a0, a1, a2, a3 = band(al, 65535), rshift(al, 16), band(ah, 65535), rshift(ah, 16)
  local b0, b1, b2, b3 = band(bl, 65535), rshift(bl, 16), band(bh, 65535), rshift(bh, 16)
  local c0 = a0 * b0
  local c1 = a0 * b1 + a1 * b0 + floor(c0 / 65536)
  local c2 = a0 * b2 + a1 * b1 + a2 * b0 + floor(c1 / 65536)
  local c3 = a0 * b3 + a1 * b2 + a2 * b1 + a3 * b0 + floor(c2 / 65536)
  return bor(c0 % 65536, lshift(c1 % 65536, 16)), bor(c2 % 65536, lshift(c3 % 65536, 16))
end

local function shl64(l, h, n)
  return lshift(l, n), bor(lshift(h, n), rshift(l, 32 - n))
end

local function shr64(l, h, n)
  return bor(rshift(l, n), lshift(h, 32 - n)), rshift(h, n)
end

local function hash64(s)
  local l, h = tobit(0x84222325), tobit(0xCBF29CE4)
  for i = 1, #s do
    l = bxor(l, sbyte(s, i))
    l, h = mul64(l, h, 0x000001B3, 0x00000100)
  end
  return l, h
end

local function mix64(hl, hh, vl, vh)
  local sl, sh = shl64(hl, hh, 6)
  local rl, rh = shr64(hl, hh, 2)
  local tl, th = add64(vl, vh, tobit(0x7F4A7C15), tobit(0x9E3779B9))
  tl, th = add64(tl, th, sl, sh)
  tl, th = add64(tl, th, rl, rh)
  local zl, zh = bxor(hl, tl), bxor(hh, th)
  local xl, xh = shr64(zl, zh, 30)
  zl, zh = mul64(bxor(zl, xl), bxor(zh, xh), tobit(0x1CE4E5B9), tobit(0xBF58476D))
  xl, xh = shr64(zl, zh, 27)
  zl, zh = mul64(bxor(zl, xl), bxor(zh, xh), tobit(0x133111EB), tobit(0x94D049BB))
  xl, xh = shr64(zl, zh, 31)
  return bxor(zl, xl), bxor(zh, xh)
end

local function unit64(l, h)
  local rl, rh = shr64(l, h, 11)
  return (u32(rh) * P32 + u32(rl)) * INV53
end

local function hk_chars(text, whole_escapes)
  local clusters = _G.unicode.graphemes or _G.unicode.chars
  local out, at = {}, 1
  while at <= #text do
    local escape = whole_escapes and sfind(text, "\\[Nnh]", at) or #text + 1
    for c in clusters(ssub(text, at, escape - 1)) do
      out[#out + 1] = c
    end
    if escape <= #text then
      out[#out + 1] = ssub(text, escape, escape + 1)
    end
    at = escape + 2
  end
  return out
end

local function hk_char_width(style, c)
  return sfind(c, "^\\[Nn]$") and 0 or (_G.aegisub.text_extents(style, c))
end

local function hk_char(b, s)
  local host_keeps_escapes = _G.unicode.graphemes ~= nil
  for _, whole_escapes in _G.ipairs({ host_keeps_escapes, not host_keeps_escapes }) do
    local left = b.left
    for k, c in _G.ipairs(hk_chars(b.text_stripped, whole_escapes)) do
      if c == s.text_stripped and abs(left - s.left) < 1e-6 then
        return k
      end
      left = left + hk_char_width(b.style, c)
    end
  end
  return 1
end

local function hk_place(kind, ol, b, s, sl)
  if kind == 0 then
    return 1, 0, 0
  end
  if kind == 1 then
    return (b and b.i or 0) + 1, 0, 0
  end
  if kind == 2 then
    if sl and sl.chars then
      local n = sl.chars.n or #sl.chars
      for k = 1, n do
        if sl.chars[k] == b then
          return (sl.i or 0) + 1, k, 0
        end
      end
    end
    return (b and b.i or 0) + 1, hk_char(b, s), 0
  end
  local furi = ol and ol.furi
  local fk = 1
  if furi then
    local n = furi.n or #furi
    for k = 1, n do
      if furi[k] == b then
        fk = k
        break
      end
    end
  end
  return (b and b.i and b.i > 0 and b.i or 0) + 1, 0, fk
end

local function hk_seed_core(scope, gl, gh, nseed, nid, kind, ol, syl1, ch1, furi1, loops)
  local nl, nh = i64(nseed)
  local l, h = mix64(tobit(gl), tobit(gh), nl, nh)
  local il, ih = hash64(nid)
  l, h = mix64(l, h, il, ih)
  if scope == 0 then
    return l, h
  end
  local tl, th = i64(ol.start_time)
  l, h = mix64(l, h, tl, th)
  local xl, xh = hash64(ol.text)
  l, h = mix64(l, h, xl, xh)
  if scope == 1 then
    return l, h
  end
  l, h = mix64(l, h, tobit(kind), 0)
  l, h = mix64(l, h, tobit(syl1), 0)
  l, h = mix64(l, h, tobit(ch1), 0)
  l, h = mix64(l, h, tobit(furi1), 0)
  if scope == 2 or not loops then
    return l, h
  end
  for k = 1, #loops, 2 do
    local a1, a2 = i64(loops[k])
    local b1, b2 = i64(loops[k + 1])
    l, h = mix64(l, h, a1, a2)
    l, h = mix64(l, h, b1, b2)
  end
  return l, h
end

local function hk_seed(scope, gl, gh, nseed, nid, kind, ol, b, s, sl, loops)
  local syl1, ch1, furi1 = 1, 0, 0
  if scope >= 2 then
    syl1, ch1, furi1 = hk_place(kind, ol, b, s, sl)
  end
  return hk_seed_core(scope, gl, gh, nseed, nid, kind, ol, syl1, ch1, furi1, loops)
end

function hk_rand_e(scope, gl, gh, nseed, nid, e, lo, hi, step)
  local l, h = hk_seed_core(scope, gl, gh, nseed, nid, e.kind, e.ol, e.syl + 1, e.ch + 1, e.furi + 1, e.loops)
  local u = unit64(l, h)
  if step > 0 then
    local steps = floor((hi - lo) / step)
    return lo + floor(u * (steps + 1)) * step
  end
  return lo + u * (hi - lo)
end

function hk_particle_e(scope, gl, gh, nseed, nid, e, idx, area, w, ht)
  local l, h = hk_seed_core(scope, gl, gh, nseed, nid, e.kind, e.ol, e.syl + 1, e.ch + 1, e.furi + 1, e.loops)
  local jl, jh = i64(idx)
  l, h = mix64(l, h, jl, jh)
  local al, ah = mix64(l, h, 1, 0)
  local bl, bh = mix64(l, h, 2, 0)
  local rl, rh = mix64(l, h, 3, 0)
  local a, bv = unit64(al, ah), unit64(bl, bh)
  local ox, oy
  if area == 1 then
    local r, turn = sqrt(a), 2 * pi * bv
    ox, oy = w / 2 * r * cos(turn), ht / 2 * r * sin(turn)
  else
    ox, oy = (a - 0.5) * w, (bv - 0.5) * ht
  end
  return floor(ox * 1000 + 0.5) / 1000, floor(oy * 1000 + 0.5) / 1000, unit64(rl, rh)
end

function hk_round_cs(ms)
  local t = ms >= 0 and floor(ms / 10) or ceil(ms / 10)
  return t == 0 and 0 or t * 10
end

function hk_hl(b, s)
  if not b or not b.highlights then
    return 1
  end
  local n = b.highlights.n or #b.highlights
  for k = 1, n do
    local h = b.highlights[k]
    if h and h.start_time == s.start_time and h.end_time == s.end_time then
      return k
    end
  end
  return 1
end

function hk_rand(scope, gl, gh, nseed, nid, kind, ol, b, s, sl, loops, lo, hi, step)
  local l, h = hk_seed(scope, gl, gh, nseed, nid, kind, ol, b, s, sl, loops)
  local u = unit64(l, h)
  if step > 0 then
    local steps = floor((hi - lo) / step)
    return lo + floor(u * (steps + 1)) * step
  end
  return lo + u * (hi - lo)
end

function hk_particle(scope, gl, gh, nseed, nid, kind, ol, b, s, sl, loops, idx, area, w, ht, part)
  local l, h = hk_seed(scope, gl, gh, nseed, nid, kind, ol, b, s, sl, loops)
  local jl, jh = i64(idx)
  l, h = mix64(l, h, jl, jh)
  if part == 3 then
    local rl, rh = mix64(l, h, 3, 0)
    return unit64(rl, rh)
  end
  local al, ah = mix64(l, h, 1, 0)
  local bl, bh = mix64(l, h, 2, 0)
  local a, bv = unit64(al, ah), unit64(bl, bh)
  local v
  if area == 1 then
    local r, turn = sqrt(a), 2 * pi * bv
    v = part == 1 and (w / 2 * r * cos(turn)) or (ht / 2 * r * sin(turn))
  else
    v = part == 1 and ((a - 0.5) * w) or ((bv - 0.5) * ht)
  end
  return floor(v * 1000 + 0.5) / 1000
end
