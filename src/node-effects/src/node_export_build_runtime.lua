local hk_floor, hk_ceil, hk_abs, hk_sqrt, hk_cos, hk_sin, hk_pi, hk_max, hk_min, hk_huge =
  math.floor, math.ceil, math.abs, math.sqrt, math.cos, math.sin, math.pi, math.max, math.min, math.huge
local hk_fmt, hk_sub, hk_find, hk_gsub, hk_gmatch, hk_upper =
  string.format, string.sub, string.find, string.gsub, string.gmatch, string.upper
local hk_tonum, hk_tostr, hk_type = _G.tonumber, _G.tostring, _G.type

local function hk_round_place(v, tenths)
  return tenths and (hk_floor(v * 10 + 0.5) / 10) or hk_floor(v + 0.5)
end

function hk_num(v)
  if v ~= v then
    return "nan"
  end
  if v == hk_huge then
    return "inf"
  end
  if v == -hk_huge then
    return "-inf"
  end
  if v == 0 then
    return "0"
  end
  local s = hk_fmt("%.14g", v)
  return s == "-0" and "0" or s
end

function hk_fnum(v)
  if v ~= v or hk_abs(v) == hk_huge then
    return "0"
  end
  local r = hk_floor(v * 1000 + 0.5) / 1000
  if r == 0 then
    return "0"
  end
  local s = hk_fmt("%.3f", r)
  s = hk_gsub(s, "(%.%d-)0+$", "%1")
  s = hk_gsub(s, "%.$", "")
  return s == "-0" and "0" or s
end

function hk_tag_num(v, d)
  if v ~= v or hk_abs(v) == hk_huge then
    return "0"
  end
  d = d or 2
  if d > 6 then d = 6 end
  if d <= 0 or hk_abs(v) >= 1e15 then
    local r = v >= 0 and hk_floor(v + 0.5) or -hk_floor(-v + 0.5)
    return r == 0 and "0" or hk_fmt("%.0f", r)
  end
  local scale = 10 ^ d
  local vs = v * scale
  local r = (vs >= 0 and hk_floor(vs + 0.5) or -hk_floor(-vs + 0.5)) / scale
  if r == 0 then
    return "0"
  end
  local s = hk_fmt("%." .. d .. "f", r)
  local e = #s
  while string.byte(s, e) == 48 do e = e - 1 end
  if string.byte(s, e) == 46 then e = e - 1 end
  s = hk_sub(s, 1, e)
  return s == "-0" and "0" or s
end

function hk_alpha(v)
  if v ~= v or hk_abs(v) == hk_huge then
    return "&H00&"
  end
  local n = v >= 0 and hk_floor(v + 0.5) or -hk_floor(-v + 0.5)
  if n < 0 then n = 0 elseif n > 255 then n = 255 end
  return hk_fmt("&H%02X&", n)
end

local function hk_style_col(s)
  if not s then
    return "&HFFFFFF&"
  end
  local h = hk_gsub(hk_upper(hk_tostr(s)), "^&H", "")
  h = hk_gsub(h, "&$", "")
  if #h >= 6 then
    return "&H" .. hk_sub(h, #h - 5, #h) .. "&"
  end
  return "&H" .. string.rep("0", 6 - #h) .. h .. "&"
end

local function hk_style_alpha(s)
  if not s then
    return "&H00&"
  end
  local h = hk_gsub(hk_upper(hk_tostr(s)), "^&H", "")
  h = hk_gsub(h, "&$", "")
  if #h >= 8 then
    return "&H" .. hk_sub(h, #h - 7, #h - 6) .. "&"
  end
  return "&H00&"
end

local function hk_style_rgb(s)
  local a = hk_style_col(s)
  return "#" .. hk_sub(a, 7, 8) .. hk_sub(a, 5, 6) .. hk_sub(a, 3, 4)
end

function hk_col_ass(c)
  if hk_type(c) == "string" and hk_sub(c, 1, 1) == "#" and #c == 7 then
    return "&H" .. hk_upper(hk_sub(c, 6, 7) .. hk_sub(c, 4, 5) .. hk_sub(c, 2, 3)) .. "&"
  end
  return hk_tostr(c or "&HFFFFFF&")
end

local function hk_line_align(ol)
  local h, v = ol.halign, ol.valign
  if h and v and h ~= "" and v ~= "" then
    local col = h == "left" and 1 or (h == "center" and 2 or 3)
    local row = v == "bottom" and 0 or (v == "middle" and 3 or 6)
    return col + row
  end
  return ol.styleref and ol.styleref.align or 2
end

local function hk_base_u(ol, st, tenths)
  local lleft = hk_round_place(ol.left, tenths)
  local lcenter = hk_round_place(ol.left + ol.width / 2, tenths)
  local lright = hk_round_place(ol.left + ol.width, tenths)
  local lwidth = hk_round_place(ol.width, tenths)
  local ltop = hk_round_place(ol.top, tenths)
  local lmiddle = hk_round_place(ol.middle, tenths)
  local lbottom = hk_round_place(ol.bottom, tenths)
  local lheight = hk_round_place(ol.height, tenths)
  local lx = hk_round_place(ol.x, tenths)
  local ly = hk_round_place(ol.y, tenths)
  local sr = st or ol.styleref
  return {
    n = ol.kara and ol.kara.n or 0,
    layer = ol.layer or 0,
    line_index = ol.i or 0,
    line_start = ol.start_time,
    line_end = ol.end_time,
    line_duration = ol.duration,
    line_left = lleft,
    line_center = lcenter,
    line_right = lright,
    line_width = lwidth,
    line_top = ltop,
    line_middle = lmiddle,
    line_bottom = lbottom,
    line_height = lheight,
    style_fontsize = sr and sr.fontsize or 0,
    style_scale_x = sr and sr.scale_x or 100,
    style_scale_y = sr and sr.scale_y or 100,
    style_spacing = sr and sr.spacing or 0,
    style_angle = sr and sr.angle or 0,
    style_outline = sr and sr.outline or 0,
    style_shadow = sr and sr.shadow or 0,
    style_alignment = sr and sr.align or 2,
    style_primary = hk_style_rgb(sr and sr.color1),
    style_secondary = hk_style_rgb(sr and sr.color2),
    style_outline_colour = hk_style_rgb(sr and sr.color3),
    style_back = hk_style_rgb(sr and sr.color4),
    line_alignment = hk_line_align(ol),
    _lx = lx,
    _ly = ly,
  }
end

function hk_line_elem(ol, karaok)
  local tenths = karaok == 1
  local u = hk_base_u(ol, ol.styleref, tenths)
  u.text = ol.text_stripped
  u.raw = ol.text
  u.i = ol.i or 0
  u.start = ol.start_time
  u["end"] = ol.end_time
  u.duration = ol.duration
  u.kdur = hk_floor(ol.duration / 10)
  u.mid = ol.start_time + ol.duration / 2
  u.left = u.line_left
  u.center = u.line_center
  u.right = u.line_right
  u.width = u.line_width
  u.top = u.line_top
  u.middle = u.line_middle
  u.bottom = u.line_bottom
  u.height = u.line_height
  u.x = u._lx
  u.y = u._ly
  u.position = { x = u.x, y = u.y }
  u._rs = 0
  u._re = ol.duration
  return { kind = 0, syl = 0, ch = -1, furi = -1, ol = ol, u = u, style = ol.style, s = ol.start_time, e = ol.end_time, idx = 1, cnt = 1, loops = {}, lm = {} }
end

local function hk_make_unit(ol, raw_u, text, raw_text, s_left, s_center, s_right, s_width, s_height, is_furi, st, karaok)
  local tenths = karaok == 1
  local u = hk_base_u(ol, st, tenths)
  u.text = text
  u.raw = raw_text
  u.i = raw_u.i or 0
  u.start = raw_u.start_time
  u["end"] = raw_u.end_time
  u.duration = raw_u.duration
  u.kdur = raw_u.duration / 10
  u.mid = raw_u.start_time + raw_u.duration / 2
  u.left = hk_round_place(ol.left + s_left, tenths)
  u.center = hk_round_place(ol.left + s_center, tenths)
  u.right = hk_round_place(ol.left + s_right, tenths)
  u.width = hk_round_place(s_width, tenths)
  if is_furi then
    u.bottom = u.line_top
    u.top = hk_round_place(u.line_top - s_height, tenths)
    u.middle = hk_round_place(u.line_top - s_height / 2, tenths)
  else
    u.top = u.line_top
    u.middle = u.line_middle
    u.bottom = u.line_bottom
  end
  u.height = s_height
  local al = u.line_alignment
  local col = (al - 1) % 3
  u.x = col == 0 and u.left or (col == 1 and u.center or u.right)
  u.y = al >= 7 and u.top or (al >= 4 and u.middle or u.bottom)
  u.position = { x = u.x, y = u.y }
  u._rs = raw_u.start_time
  u._re = raw_u.end_time
  return u
end

local function hk_blank(text, dur, karaok)
  if dur <= 0 and karaok ~= 1 then
    return true
  end
  if not text or #text == 0 then
    return true
  end
  local t = hk_gsub(text, "[ \t\n\r]", "")
  t = hk_gsub(t, "\227\128\128", "")
  return #t == 0
end

local function hk_copy_loops(e)
  local nl, nm = {}, {}
  for k = 1, #e.loops do nl[k] = e.loops[k] end
  for k, v in _G.pairs(e.lm) do nm[k] = v end
  return nl, nm
end

function hk_for_each(ol, kind, skip_blank, karaok)
  local out = {}
  if kind == 0 then
    if not skip_blank or not hk_blank(ol.text_stripped, ol.duration, karaok) then
      out[1] = hk_line_elem(ol, karaok)
    end
  elseif kind == 1 then
    local n = ol.kara and ol.kara.n or 0
    for i = 0, n do
      local s = ol.kara[i]
      if s and (not skip_blank or not hk_blank(s.text_stripped, s.duration, karaok)) then
        local u = hk_make_unit(ol, s, s.text_stripped, s.text, s.left, s.center, s.right, s.width, s.height, false, s.style, karaok)
        out[#out + 1] = { kind = 1, syl = i, ch = -1, furi = -1, ol = ol, u = u, style = ol.style, s = ol.start_time + s.start_time, e = ol.start_time + s.end_time, fx = s.inline_fx or "", hl = s.highlights, loops = {}, lm = {} }
      end
    end
  elseif kind == 2 then
    local n = ol.kara and ol.kara.n or 0
    local clusters = _G.unicode.graphemes or _G.unicode.chars
    local ext = _G.aegisub.text_extents
    for i = 0, n do
      local s = ol.kara[i]
      if s then
        local left, ci = s.left, 0
        for c in clusters(s.text_stripped) do
          local w = ext(s.style, c)
          if not skip_blank or not hk_blank(c, s.duration, karaok) then
            local u = hk_make_unit(ol, s, c, c, left, left + w / 2, left + w, w, s.height, false, s.style, karaok)
            out[#out + 1] = { kind = 2, syl = i, ch = ci, furi = -1, ol = ol, u = u, style = ol.style, s = ol.start_time + s.start_time, e = ol.start_time + s.end_time, fx = s.inline_fx or "", hl = s.highlights, loops = {}, lm = {} }
          end
          left = left + w
          ci = ci + 1
        end
      end
    end
  else
    local furi = ol.furi
    local n = furi and (furi.n or #furi) or 0
    for i = 1, n do
      local f = furi[i]
      if f and (not skip_blank or not hk_blank(f.text_stripped, f.duration, karaok)) then
        local u = hk_make_unit(ol, f, f.text_stripped, f.text, f.left, f.center, f.right, f.width, f.height, true, f.style, karaok)
        local sname = (f.style and f.style.name) or ol.style
        out[#out + 1] = { kind = 3, syl = f.i and f.i > 0 and f.i or 0, ch = -1, furi = i - 1, ol = ol, u = u, style = sname, s = ol.start_time + f.start_time, e = ol.start_time + f.end_time, fx = f.inline_fx or "", hl = f.highlights, loops = {}, lm = {} }
      end
    end
  end
  local cnt = #out
  for k = 1, cnt do
    out[k].idx = k
    out[k].cnt = cnt
  end
  return out
end

function hk_highlights(list, nid, skip_blank, karaok)
  local out = {}
  for k = 1, #list do
    local p = list[k]
    local hls = p.hl
    local n = hls and (hls.n or #hls) or 0
    for hi = 1, n do
      local h = hls[hi]
      if h and (not skip_blank or not hk_blank(p.u.text, h.duration, karaok)) then
        local nl, nm = hk_copy_loops(p)
        nl[#nl + 1] = nid
        nl[#nl + 1] = hi
        local nu = {}
        for fk, fv in _G.pairs(p.u) do nu[fk] = fv end
        nu.start = h.start_time
        nu["end"] = h.end_time
        nu.duration = h.duration
        nu.kdur = h.duration / 10
        nu.mid = h.start_time + h.duration / 2
        nu._rs = h.start_time
        nu._re = h.end_time
        local hs, he = p.ol.start_time + h.start_time, p.ol.start_time + h.end_time
        nm[nid] = { idx = hi, cnt = n, s = hs, e = he, p = n > 1 and (hi - 1) / (n - 1) or 0 }
        out[#out + 1] = { kind = p.kind, syl = p.syl, ch = p.ch, furi = p.furi, ol = p.ol, u = nu, style = p.style, s = hs, e = he, fx = p.fx, hl = p.hl, idx = p.idx, cnt = p.cnt, loops = nl, lm = nm }
      end
    end
  end
  return out
end

function hk_inline_fx(list, fx)
  local out = {}
  for k = 1, #list do
    if list[k].fx == fx then
      out[#out + 1] = list[k]
    end
  end
  return out
end

function hk_repeat(list, nid, count_fn)
  local out = {}
  for k = 1, #list do
    local p = list[k]
    local c = hk_floor(count_fn(p))
    if c >= 1 then
      for j = 1, c do
        local nl, nm = hk_copy_loops(p)
        nl[#nl + 1] = nid
        nl[#nl + 1] = j
        nm[nid] = { idx = j, cnt = c }
        out[#out + 1] = { kind = p.kind, syl = p.syl, ch = p.ch, furi = p.furi, ol = p.ol, u = p.u, style = p.style, s = p.s, e = p.e, fx = p.fx, hl = p.hl, idx = p.idx, cnt = p.cnt, loops = nl, lm = nm }
      end
    end
  end
  return out
end

function hk_texture_levels(list, nid, n, levels_fn)
  local out = {}
  for k = 1, #list do
    local p = list[k]
    local levels = levels_fn(p)
    for j = 1, n do
      if levels[j] then
        local nl, nm = hk_copy_loops(p)
        nl[#nl + 1] = nid
        nl[#nl + 1] = j
        nm[nid] = { idx = j, cnt = n, rec = levels[j] }
        out[#out + 1] = { kind = p.kind, syl = p.syl, ch = p.ch, furi = p.furi, ol = p.ol, u = p.u, style = p.style, s = p.s, e = p.e, fx = p.fx, hl = p.hl, idx = p.idx, cnt = p.cnt, loops = nl, lm = nm }
      end
    end
  end
  return out
end

function hk_particles(list, nid, count_fn, w_fn, h_fn, scope, gl, gh, nseed, ngid, area)
  local out = {}
  for k = 1, #list do
    local p = list[k]
    local c = hk_floor(count_fn(p))
    local w, ht = w_fn(p), h_fn(p)
    if c >= 1 then
      for j = 1, c do
        local ox, oy, rnd = hk_particle_e(scope, gl, gh, nseed, ngid, p, j, area, w, ht)
        local nl, nm = hk_copy_loops(p)
        nl[#nl + 1] = nid
        nl[#nl + 1] = j
        nm[nid] = { idx = j, cnt = c, ox = ox, oy = oy, rnd = rnd }
        out[#out + 1] = { kind = p.kind, syl = p.syl, ch = p.ch, furi = p.furi, ol = p.ol, u = p.u, style = p.style, s = p.s, e = p.e, fx = p.fx, hl = p.hl, idx = p.idx, cnt = p.cnt, loops = nl, lm = nm }
      end
    end
  end
  return out
end

function hk_ret(mode, ol, u, a, b, which)
  local ls, le = ol.start_time, ol.end_time
  local ss, se = u._rs, u._re
  local dur = se - ss
  local s, t = ls, le
  if mode == "syl" then
    s, t = ls + ss + a, ls + se + b
  elseif mode == "presyl" then
    s, t = ls + ss + a, ls + ss + b
  elseif mode == "postsyl" then
    s, t = ls + se + a, ls + se + b
  elseif mode == "line" then
    s, t = ls + a, le + b
  elseif mode == "preline" then
    s, t = ls + a, ls + b
  elseif mode == "postline" then
    s, t = le + a, le + b
  elseif mode == "start2syl" then
    s, t = ls + a, ls + ss + b
  elseif mode == "syl2end" then
    s, t = ls + se + a, le + b
  elseif mode == "set" then
    s, t = a, b
  elseif mode == "sylpct" then
    s, t = ls + ss + dur * a / 100, ls + ss + dur * b / 100
  elseif mode == "sylstart" then
    s, t = ls + ss + a, ls + se + b
  elseif mode == "sylend" then
    s, t = ls + se + a, ls + se + b
  end
  return which == 1 and s or t
end

function hk_rel_pt(ux, uy, ox, oy, rot, sc)
  local rad = rot * hk_pi / 180
  local c, sn, k = hk_cos(rad), hk_sin(rad), sc / 100
  local dx = hk_floor(((ox * c + oy * sn) * k) * 1000 + 0.5) / 1000
  local dy = hk_floor(((-ox * sn + oy * c) * k) * 1000 + 0.5) / 1000
  return ux + dx, uy + dy
end

function hk_rel_pts(pts, ux, uy, rot, sc)
  local rad = rot * hk_pi / 180
  local c, sn, k = hk_cos(rad), hk_sin(rad), sc / 100
  local out = {}
  for i = 1, #pts do
    local ox, oy = pts[i][1], pts[i][2]
    local dx = hk_floor(((ox * c + oy * sn) * k) * 1000 + 0.5) / 1000
    local dy = hk_floor(((-ox * sn + oy * c) * k) * 1000 + 0.5) / 1000
    out[i] = { ux + dx, uy + dy }
  end
  return out
end

function hk_group_pieces(pieces, per)
  local groups = {}
  if #pieces == 0 then
    return groups
  end
  if per == "unit" then
    local by_key = {}
    for i = 1, #pieces do
      local p = pieces[i]
      local key = p.kind .. ":" .. p.syl .. ":" .. p.ch .. ":" .. p.furi
      local idx = by_key[key]
      if not idx then
        idx = #groups + 1
        by_key[key] = idx
        groups[idx] = { items = {} }
      end
      local items = groups[idx].items
      items[#items + 1] = p
    end
  else
    groups[1] = { items = pieces }
  end
  for gi = 1, #groups do
    local g = groups[gi]
    local items = g.items
    local lo, hi = items[1].s, items[1].e
    for k = 2, #items do
      if items[k].s < lo then lo = items[k].s end
      if items[k].e > hi then hi = items[k].e end
    end
    g.s = hk_round_cs(lo)
    g.e = hk_round_cs(hi)
    for k = 1, #items do
      items[k].ps = items[k].s - g.s
      items[k].pe = items[k].e - g.s
    end
  end
  return groups
end

local function hk_chord_dist(px, py, ax, ay, bx, by)
  local dx, dy = bx - ax, by - ay
  local len = hk_sqrt(dx * dx + dy * dy)
  if len == 0 then
    return hk_sqrt((px - ax) * (px - ax) + (py - ay) * (py - ay))
  end
  return hk_abs((px - ax) * dy - (py - ay) * dx) / len
end

local function hk_flat_bez(x0, y0, x1, y1, x2, y2, x3, y3, depth, out)
  if depth >= 16 or hk_max(hk_chord_dist(x1, y1, x0, y0, x3, y3), hk_chord_dist(x2, y2, x0, y0, x3, y3)) <= 0.25 then
    out[#out + 1] = { x3, y3 }
    return
  end
  local x01, y01 = (x0 + x1) / 2, (y0 + y1) / 2
  local x12, y12 = (x1 + x2) / 2, (y1 + y2) / 2
  local x23, y23 = (x2 + x3) / 2, (y2 + y3) / 2
  local x012, y012 = (x01 + x12) / 2, (y01 + y12) / 2
  local x123, y123 = (x12 + x23) / 2, (y12 + y23) / 2
  local mx, my = (x012 + x123) / 2, (y012 + y123) / 2
  hk_flat_bez(x0, y0, x01, y01, x012, y012, mx, my, depth + 1, out)
  hk_flat_bez(mx, my, x123, y123, x23, y23, x3, y3, depth + 1, out)
end

local function hk_flat_spline(a, b, c, d, out)
  local x0, y0 = (a[1] + 4 * b[1] + c[1]) / 6, (a[2] + 4 * b[2] + c[2]) / 6
  local x1, y1 = (2 * b[1] + c[1]) / 3, (2 * b[2] + c[2]) / 3
  local x2, y2 = (b[1] + 2 * c[1]) / 3, (b[2] + 2 * c[2]) / 3
  local x3, y3 = (b[1] + 4 * c[1] + d[1]) / 6, (b[2] + 4 * c[2] + d[2]) / 6
  local last = out[#out]
  if not last or last[1] ~= x0 or last[2] ~= y0 then
    out[#out + 1] = { x0, y0 }
  end
  hk_flat_bez(x0, y0, x1, y1, x2, y2, x3, y3, 0, out)
end

local function hk_draw_bbox(cmds, scale)
  local ws = {}
  for w in hk_gmatch(cmds, "%S+") do ws[#ws + 1] = w end
  local contours, cur, pending, spline = {}, {}, {}, {}
  local cx, cy, cmd, has_move = 0, 0, "", false
  local function finish()
    if #cur > 1 then contours[#contours + 1] = cur end
    cur = {}
  end
  local function end_spline(close)
    if close and #spline >= 4 then
      for i = 1, 3 do spline[#spline + 1] = spline[i] end
    end
    for i = 1, #spline - 3 do
      hk_flat_spline(spline[i], spline[i + 1], spline[i + 2], spline[i + 3], cur)
    end
    if #spline >= 4 and #cur > 0 then
      cx, cy = cur[#cur][1], cur[#cur][2]
    end
    spline = {}
  end
  local i = 1
  while i <= #ws do
    local w = ws[i]
    if #w == 1 and hk_find("mnlbspc", w, 1, true) then
      if (cmd == "s" or cmd == "p") and w ~= "p" then
        end_spline(w == "c")
      end
      cmd = w
      pending = {}
      if cmd == "c" then cmd = "" end
      if cmd == "s" then spline = { { cx, cy } } end
      i = i + 1
    else
      local x = hk_tonum(w)
      local y = i + 1 <= #ws and hk_tonum(ws[i + 1]) or nil
      if x and y then
        if cmd == "m" or cmd == "n" then
          finish()
          cur[1] = { x, y }
          cx, cy = x, y
          has_move = true
        elseif cmd == "l" and has_move then
          cur[#cur + 1] = { x, y }
          cx, cy = x, y
        elseif cmd == "b" and has_move then
          pending[#pending + 1] = { x, y }
          if #pending == 3 then
            hk_flat_bez(cx, cy, pending[1][1], pending[1][2], pending[2][1], pending[2][2], pending[3][1], pending[3][2], 0, cur)
            cx, cy = pending[3][1], pending[3][2]
            pending = {}
          end
        elseif (cmd == "s" or cmd == "p") and has_move and #spline > 0 then
          spline[#spline + 1] = { x, y }
        end
        i = i + 2
      else
        i = i + 1
      end
    end
  end
  if cmd == "s" or cmd == "p" then end_spline(false) end
  finish()
  local sc = scale > 1 and (2 ^ (1 - scale)) or 1
  local any, minx, maxx, miny, maxy = false, 0, 0, 0, 0
  for ci = 1, #contours do
    local c = contours[ci]
    for pi = 1, #c do
      local px, py = c[pi][1] * sc, c[pi][2] * sc
      if not any then
        minx, maxx, miny, maxy, any = px, px, py, py, true
      else
        if px < minx then minx = px end
        if px > maxx then maxx = px end
        if py < miny then miny = py end
        if py > maxy then maxy = py end
      end
    end
  end
  if not any then
    return { w = 0, h = 0, ox = 0, oy = 0 }
  end
  return { w = maxx - minx, h = maxy - miny, ox = minx, oy = miny }
end

local function hk_starts_tag(tags, at, name)
  local n = #name
  if at + n > #tags or hk_sub(tags, at, at) ~= "\\" then
    return false
  end
  if hk_sub(tags, at + 1, at + n) ~= name then
    return false
  end
  if at + n == #tags then
    return true
  end
  local ch = string.byte(tags, at + n + 1)
  return not ((ch >= 97 and ch <= 122) or (ch >= 65 and ch <= 90))
end

local function hk_has_shadow_conflict(tags)
  local pos_tags = { "bord", "xbord", "ybord", "shad", "blur" }
  local nz_tags = { "xshad", "yshad" }
  for i = 1, #tags do
    if hk_sub(tags, i, i) == "\\" then
      for k = 1, #pos_tags do
        local name = pos_tags[k]
        if hk_starts_tag(tags, i, name) then
          local rest = hk_sub(tags, i + 1 + #name)
          local v = hk_tonum(string.match(rest, "^[ \t]*([+-]?%d*%.?%d+)"))
          if v and v > 0 then return true end
        end
      end
      for k = 1, #nz_tags do
        local name = nz_tags[k]
        if hk_starts_tag(tags, i, name) then
          local rest = hk_sub(tags, i + 1 + #name)
          local v = hk_tonum(string.match(rest, "^[ \t]*([+-]?%d*%.?%d+)"))
          if v and v ~= 0 then return true end
        end
      end
    end
  end
  return false
end

local function hk_extract_col(tags, fallback)
  local res, depth = fallback, 0
  for i = 1, #tags do
    local ch = hk_sub(tags, i, i)
    if ch == "(" then
      depth = depth + 1
    elseif ch == ")" and depth > 0 then
      depth = depth - 1
    elseif depth == 0 and ch == "\\" then
      local after
      if hk_starts_tag(tags, i, "1c") then
        after = i + 3
      elseif hk_starts_tag(tags, i, "c") then
        after = i + 2
      end
      if after then
        local m = string.match(hk_sub(tags, after), "^(&[Hh][^&]*&)")
        if m then res = m end
      end
    end
  end
  return res
end

local function hk_extract_alpha(tags, fallback)
  local res, depth = fallback, 0
  for i = 1, #tags do
    local ch = hk_sub(tags, i, i)
    if ch == "(" then
      depth = depth + 1
    elseif ch == ")" and depth > 0 then
      depth = depth - 1
    elseif depth == 0 and ch == "\\" then
      local after
      if hk_starts_tag(tags, i, "1a") then
        after = i + 3
      elseif hk_starts_tag(tags, i, "alpha") then
        after = i + 6
      end
      if after then
        local m = string.match(hk_sub(tags, after), "^(&[Hh][^&]*&)")
        if m then res = m end
      end
    end
  end
  return res
end

local function hk_line_placement(emit_tags, style_align)
  local align, pos_x, pos_y, pos_set, an_set = style_align, nil, nil, false, false
  local at, len = 1, #emit_tags
  while at <= len do
    local ch = hk_sub(emit_tags, at, at)
    if ch == "\\" and (hk_sub(emit_tags, at + 1, at + 4) == "pos(" or hk_sub(emit_tags, at + 1, at + 5) == "move(") then
      local is_pos = hk_sub(emit_tags, at + 1, at + 4) == "pos("
      local open = hk_find(emit_tags, "(", at, true)
      local close = hk_find(emit_tags, ")", open, true)
      local inside = hk_sub(emit_tags, open + 1, close and (close - 1) or len)
      if not pos_set then
        local args = {}
        local p = 1
        while true do
          local comma = hk_find(inside, ",", p, true)
          args[#args + 1] = hk_sub(inside, p, comma and (comma - 1) or #inside)
          if not comma then break end
          p = comma + 1
        end
        if #args >= (is_pos and 2 or 4) then
          local x, y = hk_tonum(args[1]), hk_tonum(args[2])
          if x and y then
            pos_x, pos_y, pos_set = x, y, true
          end
        end
      end
      at = close and (close + 1) or (len + 1)
    else
      if not an_set and ch == "\\" and hk_sub(emit_tags, at + 1, at + 2) == "an" and at + 3 <= len then
        local d = string.byte(emit_tags, at + 3)
        if d >= 49 and d <= 57 then
          align = d - 48
          an_set = true
        end
      end
      at = at + 1
    end
  end
  return align, pos_x, pos_y
end

local function hk_built_places(metrics, ol, emit_tags, res_x, res_y)
  local out = {}
  if #metrics == 0 then return out end
  local sr = ol.styleref
  local align, pos_x, pos_y = hk_line_placement(emit_tags, sr and sr.align or 2)
  if align < 1 or align > 9 then align = 2 end
  local col = (align - 1) % 3
  local total_w, max_h = 0, 0
  for i = 1, #metrics do
    total_w = total_w + metrics[i].w
    if metrics[i].h > max_h then max_h = metrics[i].h end
  end
  local line_left, line_top = 0, 0
  if pos_x then
    line_left = pos_x - (col == 0 and 0 or (col == 1 and total_w / 2 or total_w))
    line_top = pos_y - (align >= 7 and 0 or (align >= 4 and max_h / 2 or max_h))
  else
    local ml = (ol.margin_l and ol.margin_l > 0) and ol.margin_l or (sr and sr.margin_l or 0)
    local mr = (ol.margin_r and ol.margin_r > 0) and ol.margin_r or (sr and sr.margin_r or 0)
    local mv = (ol.margin_t and ol.margin_t > 0) and ol.margin_t or (sr and sr.margin_t or 0)
    if col == 0 then
      line_left = ml
    elseif col == 1 then
      line_left = (res_x - ml - mr - total_w) / 2 + ml
    else
      line_left = res_x - mr - total_w
    end
    if align <= 3 then
      line_top = res_y - mv - max_h
    elseif align <= 6 then
      line_top = (res_y - mv - mv - max_h) / 2 + mv
    else
      line_top = mv
    end
  end
  local cx = line_left
  for i = 1, #metrics do
    local m = metrics[i]
    local ptop = line_top + (max_h - m.h)
    local px = (col == 0 and cx or (col == 1 and cx + m.w / 2 or cx + m.w)) + m.ox
    local py = (align >= 7 and ptop or (align >= 4 and ptop + m.h / 2 or ptop + m.h)) + m.oy
    out[i] = { x = px, y = py }
    cx = cx + m.w
  end
  return out
end

local function hk_shadow_move(mv, place, clean, style_col, style_alpha)
  local pts = mv.pts
  if not pts or #pts < 2 then return "" end
  local out = "\\1a&HFF&\\3a&HFF&\\bord0\\4c" .. hk_extract_col(clean, style_col) .. "\\4a" .. hk_extract_alpha(clean, style_alpha)
  local prec = mv.prec
  if prec == nil then prec = 2 end
  local function off(p)
    return "\\xshad" .. hk_tag_num(p[1] - place.x, prec) .. "\\yshad" .. hk_tag_num(p[2] - place.y, prec)
  end
  out = out .. off(pts[1])
  local steps = #pts - 1
  local lens, total = {}, 0
  for i = 1, steps do
    local dx, dy = pts[i + 1][1] - pts[i][1], pts[i + 1][2] - pts[i][2]
    local d = hk_sqrt(dx * dx + dy * dy)
    lens[i] = d
    total = total + d
  end
  local by_len = mv.timing ~= "even" and total > 0
  local span = mv.t2 - mv.t1
  local walked = 0
  for i = 1, steps do
    local f0 = by_len and (walked / total) or ((i - 1) / steps)
    walked = walked + lens[i]
    local f1 = by_len and (walked / total) or (i / steps)
    out = out .. "\\t(" .. hk_tag_num(mv.t1 + span * f0, 0) .. "," .. hk_tag_num(mv.t1 + span * f1, 0) .. "," .. off(pts[i + 1]) .. ")"
  end
  return out
end

function hk_set_move(mref, id, pts, timing, t1, t2, prec)
  mref.m = { id = id, pts = pts, timing = timing, t1 = t1, t2 = t2, prec = prec }
  return "\31"
end

function hk_compile_path(src)
  local fn, err = _G.loadstring("return function(t,index,count,u) return " .. src .. "\nend")
  if not fn then _G.error(err) end
  return fn()
end

function hk_eval_path(fn, u, idx, cnt, t1, t2)
  local dur = hk_max(0, t2 - t1)
  local steps = hk_max(1, hk_min(60, hk_ceil(dur / 40)))
  local pts = {}
  for s = 0, steps do
    local x, y = fn(s / steps, idx, cnt, u)
    pts[s + 1] = { x, y }
  end
  return pts
end

function hk_format_built(pieces, emit_tags, emit_unit_text, has_moves, ol, meta)
  if has_moves then
    local metrics = {}
    local ext = _G.aegisub.text_extents
    local xfac = (meta and meta.video_x_correct_factor) or 1
    for i = 1, #pieces do
      local bp = pieces[i]
      if bp.draw then
        metrics[i] = hk_draw_bbox(bp.draw, bp.scale)
      else
        local txt = bp.has_text and bp.text or (emit_unit_text == "raw" and bp.uraw or (emit_unit_text ~= "none" and bp.utext or ""))
        if ol.styleref and txt ~= "" then
          local w, h = ext(ol.styleref, txt)
          metrics[i] = { w = (w or 0) * xfac, h = h or 0, ox = 0, oy = 0 }
        else
          metrics[i] = { w = 0, h = 0, ox = 0, oy = 0 }
        end
      end
    end
    local rx = (meta and meta.res_x and meta.res_x > 0) and meta.res_x or 1280
    local ry = (meta and meta.res_y and meta.res_y > 0) and meta.res_y or 720
    local places = hk_built_places(metrics, ol, emit_tags, rx, ry)
    local scol = hk_style_col(ol.styleref and ol.styleref.color1)
    local salpha = hk_style_alpha(ol.styleref and ol.styleref.color1)
    for i = 1, #pieces do
      local bp = pieces[i]
      if bp.move then
        local clean = hk_gsub(bp.tags, "\31", "")
        if hk_has_shadow_conflict(clean) then
          bp.tags = clean
        else
          local rep = hk_shadow_move(bp.move, places[i], clean, scol, salpha)
          local at = hk_find(bp.tags, "\31", 1, true)
          if at then
            bp.tags = hk_sub(bp.tags, 1, at - 1) .. rep .. hk_gsub(hk_sub(bp.tags, at + 1), "\31", "")
          else
            bp.tags = bp.tags .. rep
          end
        end
      end
    end
  end
  local out = emit_tags ~= "" and ("{" .. emit_tags .. "}") or ""
  for i = 1, #pieces do
    local bp = pieces[i]
    if bp.draw then
      out = out .. "{" .. bp.tags .. "\\p" .. bp.scale .. "}" .. bp.draw .. "{\\p0}"
    else
      if bp.tags ~= "" then
        out = out .. "{" .. bp.tags .. "}"
      end
      if bp.has_text then
        out = out .. bp.text
      elseif emit_unit_text == "raw" then
        out = out .. bp.uraw
      elseif emit_unit_text ~= "none" then
        out = out .. bp.utext
      end
    end
  end
  return out
end

function hk_trunc(v)
  return v >= 0 and hk_floor(v) or hk_ceil(v)
end

function hk_sort_built(rows)
  _G.table.sort(rows, function(a, b)
    local ka, kb = a.k, b.k
    local n = #ka < #kb and #ka or #kb
    for i = 1, n do
      if ka[i] ~= kb[i] then
        return ka[i] < kb[i]
      end
    end
    if #ka ~= #kb then
      return #ka < #kb
    end
    return a._seq < b._seq
  end)
  return rows
end

function hk_apply_built(line, b, restyle)
  line.start_time = b.s
  line.end_time = b.e
  if b.layer ~= nil then
    line.layer = b.layer
  end
  if b.style and b.style ~= line.style and restyle then
    restyle(b.style)
  end
  return b.text
end
