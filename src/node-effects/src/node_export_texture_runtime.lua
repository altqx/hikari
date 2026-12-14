do
local tx_concat, tx_error = _G.table.concat, _G.error
local tx_fmt = string.format
local TX_TWO32 = 4294967296
local tx_perms, tx_memo, tx_line = {}, {}, nil
local tx_cur = {}

local function tx_perm(sl, sh)
  local key = sl .. ":" .. sh
  local p = tx_perms[key]
  if p then
    return p
  end
  p = {}
  for i = 0, 255 do
    p[i] = i
  end
  for i = 255, 1, -1 do
    local ml, mh = mix64(sl, sh, i, 0)
    local j = floor(unit64(ml, mh) * (i + 1))
    if j > i then
      j = i
    end
    p[i], p[j] = p[j], p[i]
  end
  tx_perms[key] = p
  return p
end

local function tx_lat(f)
  if f ~= f or f <= -9223372036854775808 then
    return 0
  end
  if f >= 9223372036854775807 then
    return 255
  end
  return f % 256
end

local function tx_fade(t)
  return t * t * t * (t * (t * 6 - 15) + 10)
end

local function tx_lerp(t, a, b)
  return a + t * (b - a)
end

local function tx_corner(p, value, i, x, y, z)
  local h = p[band(i, 255)]
  if value then
    return h / 255
  end
  h = band(h, 15)
  local u = h < 8 and x or y
  local v
  if h < 4 then
    v = y
  elseif h == 12 or h == 14 then
    v = x
  else
    v = z
  end
  return (band(h, 1) == 0 and u or -u) + (band(h, 2) == 0 and v or -v)
end

local function tx_noise(p, value, x, y, z)
  local fx, fy, fz = floor(x), floor(y), floor(z)
  local xi, yi, zi = tx_lat(fx), tx_lat(fy), tx_lat(fz)
  x, y, z = x - fx, y - fy, z - fz
  local u, v, w = tx_fade(x), tx_fade(y), tx_fade(z)
  local a = p[xi] + yi
  local aa = p[band(a, 255)] + zi
  local ab = p[band(a + 1, 255)] + zi
  local b = p[band(xi + 1, 255)] + yi
  local ba = p[band(b, 255)] + zi
  local bb = p[band(b + 1, 255)] + zi
  return tx_lerp(w,
    tx_lerp(v,
      tx_lerp(u, tx_corner(p, value, aa, x, y, z), tx_corner(p, value, ba, x - 1, y, z)),
      tx_lerp(u, tx_corner(p, value, ab, x, y - 1, z), tx_corner(p, value, bb, x - 1, y - 1, z))),
    tx_lerp(v,
      tx_lerp(u, tx_corner(p, value, aa + 1, x, y, z - 1), tx_corner(p, value, ba + 1, x - 1, y, z - 1)),
      tx_lerp(u, tx_corner(p, value, ab + 1, x, y - 1, z - 1), tx_corner(p, value, bb + 1, x - 1, y - 1, z - 1))))
end

local function tx_frac(v)
  return v - floor(v)
end

local function tx_pattern(r, qx, qy)
  local shape = r.shape
  if shape == 0 then
    return tx_frac((qx * r.c - qy * r.s) / r.size) < r.ratio and 1 or 0
  elseif shape == 1 then
    local u = tx_frac((qx * r.c - qy * r.s) / r.size) < r.ratio
    local w = tx_frac((qx * r.s + qy * r.c) / r.size) < r.ratio
    return u ~= w and 1 or 0
  elseif shape == 2 then
    local dx, dy = qx - r.fx, qy - r.fy
    return tx_frac(sqrt(dx * dx + dy * dy) / r.size) < r.ratio and 1 or 0
  elseif shape == 3 then
    local ex, ey = r.tx - r.fx, r.ty - r.fy
    local len2 = ex * ex + ey * ey
    if len2 > 0 then
      return ((qx - r.fx) * ex + (qy - r.fy) * ey) / len2
    end
    return 0
  end
  local ex, ey = r.tx - r.fx, r.ty - r.fy
  local len = sqrt(ex * ex + ey * ey)
  local dx, dy = qx - r.fx, qy - r.fy
  if len > 0 then
    return sqrt(dx * dx + dy * dy) / len
  end
  return 0
end

local function tx_cells(p, r, x, y)
  local fx, fy = floor(x), floor(y)
  local d1, d2, cell = 1 / 0, 1 / 0, 0
  for dy = -1, 1 do
    for dx = -1, 1 do
      local cx, cy = fx + dx, fy + dy
      local h = p[band(p[tx_lat(cx)] + tx_lat(cy), 255)]
      local px = cx + 0.5 + r.jit * (p[h] / 255 - 0.5)
      local py = cy + 0.5 + r.jit * (p[band(h + 85, 255)] / 255 - 0.5)
      local d = (px - x) * (px - x) + (py - y) * (py - y)
      if d < d1 then
        d2, d1 = d1, d
        cell = p[band(h + 170, 255)] / 255
      elseif d < d2 then
        d2 = d
      end
    end
  end
  if r.out == 0 then
    return sqrt(d1)
  elseif r.out == 1 then
    return sqrt(d2) - sqrt(d1)
  end
  return cell
end

local function tx_clamp(v)
  if v ~= v or v < 0 then
    return 0
  end
  if v > 1 then
    return 1
  end
  return v
end

local function tx_at(tx, x, y)
  local r = tx.r
  if r.mix then
    local a, b = tx_at(tx.a, x, y), tx_at(tx.b, x, y)
    local op = r.mix
    if op == 1 then
      return tx_clamp(a + tx.m * (b - a))
    elseif op == 2 then
      return tx_clamp(a + b)
    elseif op == 3 then
      return tx_clamp(a * b)
    elseif op == 4 then
      return tx_clamp(a < b and a or b)
    end
    return tx_clamp(a > b and a or b)
  end
  if r.adjust then
    local v = tx_at(tx.i, x, y)
    if r.high == r.low then
      v = v >= r.low and 1 or 0
    else
      v = tx_clamp((v - r.low) / (r.high - r.low))
    end
    if r.inv then
      return 1 - v
    end
    return v
  end
  local qx, qy = x - tx.ox, y - tx.oy
  local v
  if r.noise then
    local z = 0
    if r.period > 0 then
      z = tx.t / r.period
    end
    x, y = qx / r.size, qy / r.size
    local total, norm, amp, freq = 0, 0, 1, 1
    for _ = 1, r.oct do
      total = total + amp * tx_noise(tx.p, r.value, x * freq, y * freq, z * freq)
      norm = norm + amp
      amp = amp * r.rough
      freq = freq * r.det
    end
    v = 0
    if norm > 0 then
      v = total / norm
    end
    if not r.value then
      v = v * 0.5 + 0.5
    end
  elseif r.cells then
    v = tx_cells(tx.p, r, qx / r.size, qy / r.size)
  else
    v = tx_pattern(r, qx, qy)
  end
  return tx_clamp(v)
end

local function tx_threshold(k, n)
  return (k - 1) / n
end

local function tx_edges(lo, hi, cell)
  local n = ceil((hi - lo) / cell)
  if not (n >= 1) then
    n = 1
  end
  local out = {}
  for i = 0, n - 1 do
    out[i + 1] = lo + i * cell
  end
  out[n + 1] = hi
  return out
end

local function tx_grid(l, t, r, b, cell)
  local cols = ceil((r - l) / cell) + 3
  local rows = ceil((b - t) / cell) + 3
  if not (cols * rows <= 4000000) then
    tx_error("samples more than 4 000 000 points: use a larger cell or a smaller region")
  end
  return tx_edges(l, r, cell), tx_edges(t, b, cell)
end

local function tx_runs(tx, l, t, r, b, cell, sets, wanted)
  local xs, ys = tx_grid(l, t, r, b, cell)
  local out = {}
  for k = 1, sets do
    out[k] = {}
  end
  local row, nr = {}, #xs - 1
  for j = 1, #ys - 1 do
    local y0, y1 = ys[j], ys[j + 1]
    local cy = (y0 + y1) / 2
    for i = 1, nr do
      row[i] = tx_at(tx, (xs[i] + xs[i + 1]) / 2, cy)
    end
    for k = 1, sets do
      local lv = out[k]
      local i = 1
      while i <= nr do
        if not wanted(k, row[i]) then
          i = i + 1
        else
          local s = i
          while i <= nr and wanted(k, row[i]) do
            i = i + 1
          end
          lv[#lv + 1] = { xs[s], y0, xs[s], y1, xs[i], y1, xs[i], y0 }
        end
      end
    end
  end
  return out
end

local function tx_blocky(tx, l, t, r, b, o)
  local n, banded = o.n, o.banded
  return tx_runs(tx, l, t, r, b, o.cell, n, function(k, v)
    local q = floor(v * n) + 1
    if q > n then
      q = n
    end
    if banded then
      return q == k
    end
    return q >= k
  end)
end

local function tx_trace(xs, ys, vals, thr)
  local nx, ny = #xs, #ys
  local w, h = nx + 2, ny + 2
  local function value(i, j)
    if i == 0 or j == 0 or i > nx or j > ny then
      return nil
    end
    return vals[(j - 1) * nx + i]
  end
  local function inside(i, j)
    local v = value(i, j)
    return v ~= nil and v >= thr
  end
  local nxt = {}
  for e = 1, 2 * w * h do
    nxt[e] = -1
  end
  local ci, cj, ins, edges, enters, exits = {}, {}, {}, {}, {}, {}
  for j = 0, h - 2 do
    for i = 0, w - 2 do
      ci[1], cj[1] = i, j
      ci[2], cj[2] = i + 1, j
      ci[3], cj[3] = i + 1, j + 1
      ci[4], cj[4] = i, j + 1
      for k = 1, 4 do
        ins[k] = inside(ci[k], cj[k])
      end
      edges[1] = 2 * (j * w + i)
      edges[2] = 2 * (j * w + i + 1) + 1
      edges[3] = 2 * ((j + 1) * w + i)
      edges[4] = 2 * (j * w + i) + 1
      local ne, nx2 = 0, 0
      for k = 1, 4 do
        local a, b = ins[k], ins[k % 4 + 1]
        if not a and b then
          ne = ne + 1
          enters[ne] = k
        elseif a and not b then
          nx2 = nx2 + 1
          exits[nx2] = k
        end
      end
      if ne == 1 then
        nxt[edges[enters[1]] + 1] = edges[exits[1]]
      elseif ne == 2 then
        local sum = 0
        for k = 1, 4 do
          sum = sum + (value(ci[k], cj[k]) or 0)
        end
        local step = sum / 4 >= thr and 3 or 1
        for q = 1, 2 do
          local k = enters[q]
          nxt[edges[k] + 1] = edges[(k - 1 + step) % 4 + 1]
        end
      end
    end
  end
  local function crossing(edge)
    local c = floor(edge / 2)
    local ai, aj = c % w, floor(c / w)
    local bi, bj = ai, aj + 1
    if edge % 2 == 0 then
      bi, bj = ai + 1, aj
    end
    if not inside(ai, aj) then
      ai, aj, bi, bj = bi, bj, ai, aj
    end
    local vin = value(ai, aj)
    local px, py = 0, 0
    if vin then
      px, py = xs[ai], ys[aj]
    else
      vin = 0
    end
    local vout = value(bi, bj)
    if vout == nil then
      return px, py
    end
    local t = (thr - vin) / (vout - vin)
    return px + t * (xs[bi] - px), py + t * (ys[bj] - py)
  end
  local loops = {}
  for s = 0, 2 * w * h - 1 do
    if nxt[s + 1] ~= -1 then
      local pts, at = {}, s
      while nxt[at + 1] ~= -1 do
        local x, y = crossing(at)
        pts[#pts + 1] = x
        pts[#pts + 1] = y
        local to = nxt[at + 1]
        nxt[at + 1] = -1
        at = to
      end
      loops[#loops + 1] = pts
    end
  end
  return loops
end

local function tx_d2(ax, ay, bx, by)
  return (ax - bx) * (ax - bx) + (ay - by) * (ay - by)
end

local function tx_simplify(pts, tol)
  local n = #pts / 2
  if n < 4 or tol <= 0 then
    return pts
  end
  local x0, y0 = pts[1], pts[2]
  local far = 0
  for i = 1, n - 1 do
    if tx_d2(x0, y0, pts[2 * i + 1], pts[2 * i + 2]) > tx_d2(x0, y0, pts[2 * far + 1], pts[2 * far + 2]) then
      far = i
    end
  end
  if far == 0 then
    return { x0, y0 }
  end
  local tol2 = tol * tol
  local keep = { [0] = true, [far] = true }
  local stack, top = { 0, far, far, n }, 4
  while top > 0 do
    local a, b = stack[top - 1], stack[top]
    top = top - 2
    if b - a >= 2 then
      local pax, pay = pts[2 * a + 1], pts[2 * a + 2]
      local bi = b % n
      local ex, ey = pts[2 * bi + 1] - pax, pts[2 * bi + 2] - pay
      local len2 = ex * ex + ey * ey
      local worst, ws = a, 0
      for i = a + 1, b - 1 do
        local px, py = pts[2 * i + 1], pts[2 * i + 2]
        local score
        if len2 > 0 then
          local cross = ex * (py - pay) - ey * (px - pax)
          score = cross * cross / len2
        else
          score = tx_d2(px, py, pax, pay)
        end
        if score > ws then
          ws = score
          worst = i
        end
      end
      if ws > tol2 then
        keep[worst] = true
        stack[top + 1], stack[top + 2] = worst, b
        stack[top + 3], stack[top + 4] = a, worst
        top = top + 4
      end
    end
  end
  local out = {}
  for i = 0, n - 1 do
    if keep[i] then
      out[#out + 1] = pts[2 * i + 1]
      out[#out + 1] = pts[2 * i + 2]
    end
  end
  return out
end

local function tx_reversed(pts)
  local out, n = {}, #pts / 2
  for i = n - 1, 0, -1 do
    out[#out + 1] = pts[2 * i + 1]
    out[#out + 1] = pts[2 * i + 2]
  end
  return out
end

local function tx_sample(tx, l, t, r, b, cell)
  local xs, ys = tx_grid(l, t, r, b, cell)
  local vals, nv = {}, 0
  for j = 1, #ys do
    local y = ys[j]
    for i = 1, #xs do
      nv = nv + 1
      vals[nv] = tx_at(tx, xs[i], y)
    end
  end
  return xs, ys, vals
end

local function tx_smooth(tx, l, t, r, b, o)
  local xs, ys, vals = tx_sample(tx, l, t, r, b, o.cell)
  local stacked = {}
  for k = 1, o.n do
    local loops = tx_trace(xs, ys, vals, tx_threshold(k, o.n))
    for q = 1, #loops do
      loops[q] = tx_simplify(loops[q], o.tol)
    end
    stacked[k] = loops
  end
  if not o.banded then
    return stacked
  end
  local out = {}
  for k = 1, o.n do
    local loops = {}
    for q = 1, #stacked[k] do
      loops[#loops + 1] = stacked[k][q]
    end
    local above = stacked[k + 1]
    if above then
      for q = 1, #above do
        loops[#loops + 1] = tx_reversed(above[q])
      end
    end
    out[k] = loops
  end
  return out
end

local function tx_area2(pts)
  local n, s = #pts / 2, 0
  for i = 0, n - 1 do
    local k = (i + 1) % n
    s = s + (pts[2 * k + 1] * pts[2 * i + 2] - pts[2 * i + 1] * pts[2 * k + 2])
  end
  return s
end

local function tx_outer(pts)
  if tx_area2(pts) < 0 then
    return tx_reversed(pts)
  end
  return pts
end

local function tx_keeps(edge, x, y, l, t, r, b)
  if edge == 1 then
    return x >= l
  elseif edge == 2 then
    return x <= r
  elseif edge == 3 then
    return y >= t
  end
  return y <= b
end

local function tx_cut(edge, ax, ay, bx, by, l, t, r, b)
  if edge == 1 then
    local q = (l - ax) / (bx - ax)
    return l, ay + q * (by - ay)
  elseif edge == 2 then
    local q = (r - ax) / (bx - ax)
    return r, ay + q * (by - ay)
  elseif edge == 3 then
    local q = (t - ay) / (by - ay)
    return ax + q * (bx - ax), t
  end
  local q = (b - ay) / (by - ay)
  return ax + q * (bx - ax), b
end

local function tx_clip_convex(poly, l, t, r, b)
  local pts = poly
  for edge = 1, 4 do
    local n = #pts / 2
    if n == 0 then
      break
    end
    local out = {}
    for k = 0, n - 1 do
      local ka = (k + n - 1) % n
      local ax, ay, bx, by = pts[2 * ka + 1], pts[2 * ka + 2], pts[2 * k + 1], pts[2 * k + 2]
      local ia, ib = tx_keeps(edge, ax, ay, l, t, r, b), tx_keeps(edge, bx, by, l, t, r, b)
      if ia and ib then
        out[#out + 1] = bx
        out[#out + 1] = by
      elseif ia then
        local cx, cy = tx_cut(edge, ax, ay, bx, by, l, t, r, b)
        out[#out + 1] = cx
        out[#out + 1] = cy
      elseif ib then
        local cx, cy = tx_cut(edge, ax, ay, bx, by, l, t, r, b)
        out[#out + 1] = cx
        out[#out + 1] = cy
        out[#out + 1] = bx
        out[#out + 1] = by
      end
    end
    pts = out
  end
  return pts
end

local function tx_add(pieces, outer, hole, l, t, r, b)
  pieces.count = pieces.count + 1
  if pieces.count > 200000 then
    tx_error("makes more than 200 000 pieces: use a larger size or a smaller region")
  end
  local o = tx_clip_convex(outer, l, t, r, b)
  if #o < 6 then
    return
  end
  pieces[#pieces + 1] = tx_outer(o)
  if hole then
    local hp = tx_clip_convex(hole, l, t, r, b)
    if #hp >= 6 then
      pieces[#pieces + 1] = tx_reversed(tx_outer(hp))
    end
  end
end

local function tx_polygon(cx, cy, radius)
  local out = {}
  for i = 1, 64 do
    out[2 * i - 1] = cx + radius * hk_tx_rc[i]
    out[2 * i] = cy + radius * hk_tx_rs[i]
  end
  return out
end

local function tx_binary(tx, l, t, r, b, ones, pieces)
  local rc = tx.r
  local size, ratio, c, s = rc.size, rc.ratio, rc.c, rc.s
  local ox, oy = tx.ox, tx.oy
  local qx = { l - ox, l - ox, r - ox, r - ox }
  local qy = { t - oy, b - oy, b - oy, t - oy }
  local function screen(u, w)
    return ox + u * size * c + w * size * s, oy - u * size * s + w * size * c
  end
  local umin, umax, wmin, wmax = 1 / 0, -1 / 0, 1 / 0, -1 / 0
  for k = 1, 4 do
    local u = (qx[k] * c - qy[k] * s) / size
    if u < umin then
      umin = u
    end
    if u > umax then
      umax = u
    end
  end
  for k = 1, 4 do
    local w = (qx[k] * s + qy[k] * c) / size
    if w < wmin then
      wmin = w
    end
    if w > wmax then
      wmax = w
    end
  end
  local function band_of(lo, hi)
    if ones then
      return lo, lo + ratio
    end
    return lo + ratio, hi
  end
  local function quad(u0, u1, v0, v1)
    local ax, ay = screen(u0, v0)
    local bx, by = screen(u0, v1)
    local cx, cy = screen(u1, v1)
    local dx, dy = screen(u1, v0)
    tx_add(pieces, { ax, ay, bx, by, cx, cy, dx, dy }, nil, l, t, r, b)
  end
  if rc.shape == 0 then
    local w0, w1 = floor(wmin) - 1, ceil(wmax) + 1
    for m = floor(umin), floor(umax) do
      local u0, u1 = band_of(m, m + 1)
      quad(u0, u1, w0, w1)
    end
  elseif rc.shape == 1 then
    for m = floor(umin), floor(umax) do
      for n = floor(wmin), floor(wmax) do
        if ones then
          quad(m + ratio, m + 1, n, n + ratio)
          quad(m, m + ratio, n + ratio, n + 1)
        else
          quad(m, m + ratio, n, n + ratio)
          quad(m + ratio, m + 1, n + ratio, n + 1)
        end
      end
    end
  elseif rc.shape == 2 then
    local cx, cy = ox + rc.fx, oy + rc.fy
    local rmax = 0
    for k = 1, 4 do
      local x = k <= 2 and l or r
      local y = (k == 1 or k == 4) and t or b
      local d = sqrt((x - cx) * (x - cx) + (y - cy) * (y - cy))
      if d > rmax then
        rmax = d
      end
    end
    rmax = rmax / size
    for m = 0, floor(rmax) do
      local r0, r1 = band_of(m, m + 1)
      if r1 > r0 then
        local hole = nil
        if r0 > 0 then
          hole = tx_polygon(cx, cy, r0 * size)
        end
        tx_add(pieces, tx_polygon(cx, cy, r1 * size), hole, l, t, r, b)
      end
    end
  end
end

local function tx_covers(lo, hi, v)
  return lo <= v and (hi == nil or v < hi)
end

local function tx_exact(tx, l, t, r, b, covers)
  local rc = tx.r
  if rc.shape == nil or rc.shape == 3 then
    return nil
  end
  local whole = { l, t, l, b, r, b, r, t }
  local out = {}
  for k = 1, #covers do
    local lo, hi = covers[k][1], covers[k][2]
    local pieces = { count = 0 }
    if rc.shape == 4 then
      local ex, ey = rc.tx - rc.fx, rc.ty - rc.fy
      local len = sqrt(ex * ex + ey * ey)
      local cx, cy = tx.ox + rc.fx, tx.oy + rc.fy
      local hole = nil
      if lo > 0 then
        hole = tx_polygon(cx, cy, lo * len)
      end
      if len <= 0 then
        if tx_covers(lo, hi, 0) then
          tx_add(pieces, whole, nil, l, t, r, b)
        end
      elseif lo <= 1 then
        if hi then
          tx_add(pieces, tx_polygon(cx, cy, hi * len), hole, l, t, r, b)
        else
          tx_add(pieces, whole, hole, l, t, r, b)
        end
      end
    else
      local zeros, ones = tx_covers(lo, hi, 0), tx_covers(lo, hi, 1)
      if zeros and ones then
        tx_add(pieces, whole, nil, l, t, r, b)
      elseif zeros or ones then
        tx_binary(tx, l, t, r, b, ones, pieces)
      end
    end
    pieces.count = nil
    out[k] = pieces
  end
  return out
end

local function tx_level_covers(n, banded)
  local covers = {}
  for k = 1, n do
    local hi = nil
    if banded and k < n then
      hi = tx_threshold(k + 1, n)
    end
    covers[k] = { tx_threshold(k, n), hi }
  end
  return covers
end

local function tx_acc(h, lo, a, b)
  local ah = floor(a / 65536)
  local al = a - ah * 65536
  local bh = floor(b / 65536)
  local bl = b - bh * 65536
  local m = ah * bl + al * bh
  local mh = floor(m / 65536)
  lo = lo + al * bl + (m - mh * 65536) * 65536
  h = h + ah * bh + mh
  local c = floor(lo / TX_TWO32)
  return h + c, lo - c * TX_TWO32
end

local function tx_rect(px, py, np, mult)
  local cx, cy, n = {}, {}, 0
  for i = 1, np do
    local x, y = px[i] / mult, py[i] / mult
    if x ~= floor(x) or y ~= floor(y) or x < -1e15 or x > 1e15 or y < -1e15 or y > 1e15 then
      return false
    end
    n = n + 1
    cx[n], cy[n] = x, y
  end
  local changed = true
  while changed and n >= 4 do
    changed = false
    for idx = 1, n do
      local p, q = (idx - 2) % n + 1, idx % n + 1
      local horiz = cy[p] == cy[idx] and cy[idx] == cy[q]
        and ((cx[p] < cx[idx] and cx[idx] < cx[q]) or (cx[p] > cx[idx] and cx[idx] > cx[q]))
      local vert = cx[p] == cx[idx] and cx[idx] == cx[q]
        and ((cy[p] < cy[idx] and cy[idx] < cy[q]) or (cy[p] > cy[idx] and cy[idx] > cy[q]))
      if horiz or vert then
        for k = idx, n - 1 do
          cx[k], cy[k] = cx[k + 1], cy[k + 1]
        end
        cx[n], cy[n] = nil, nil
        n = n - 1
        changed = true
        break
      end
    end
  end
  if n ~= 4 then
    return false
  end
  local first = -1
  for idx = 0, 3 do
    local a, b = idx + 1, (idx + 1) % 4 + 1
    local horiz = cy[a] == cy[b] and cx[a] ~= cx[b]
    local vert = cx[a] == cx[b] and cy[a] ~= cy[b]
    if not horiz and not vert then
      return false
    end
    local axis = horiz and 0 or 1
    if idx == 0 then
      first = axis
    elseif axis ~= (first + idx) % 2 then
      return false
    end
  end
  local x1, y1, x2, y2 = cx[1], cy[1], cx[1], cy[1]
  for k = 2, 4 do
    if cx[k] < x1 then
      x1 = cx[k]
    end
    if cx[k] > x2 then
      x2 = cx[k]
    end
    if cy[k] < y1 then
      y1 = cy[k]
    end
    if cy[k] > y2 then
      y2 = cy[k]
    end
  end
  return tx_fmt("%d,%d,%d,%d", x1, y1, x2, y2)
end

local function tx_drawing(loops, scale)
  local mult = 1
  for _ = 2, scale do
    mult = mult * 2
  end
  local parts, ah, al = {}, 0, 0
  local lastx, lasty, lastn
  for li = 1, #loops do
    local l = loops[li]
    local px, py, np = {}, {}, 0
    for i = 1, #l, 2 do
      local qx, qy = floor(l[i] * mult + 0.5), floor(l[i + 1] * mult + 0.5)
      if np == 0 or px[np] ~= qx or py[np] ~= qy then
        np = np + 1
        px[np], py[np] = qx, qy
      end
    end
    while np > 1 and px[1] == px[np] and py[1] == py[np] do
      px[np], py[np] = nil, nil
      np = np - 1
    end
    if np >= 3 then
      local h, lo = 0, 0
      for i = 1, np do
        local k = i % np + 1
        h, lo = tx_acc(h, lo, px[k], py[i])
        h, lo = tx_acc(h, lo, -px[i], py[k])
      end
      if h ~= 0 or lo ~= 0 then
        al = al + lo
        ah = ah + h
        local c = floor(al / TX_TWO32)
        ah, al = ah + c, al - c * TX_TWO32
        local s = { tx_fmt("m %d %d l", px[1], py[1]) }
        for i = 2, np do
          s[i] = tx_fmt("%d %d", px[i], py[i])
        end
        parts[#parts + 1] = tx_concat(s, " ")
        lastx, lasty, lastn = px, py, np
      end
    end
  end
  if ah > 0 or (ah == 0 and al > 0) then
    local rect = false
    if #parts == 1 then
      rect = tx_rect(lastx, lasty, lastn, mult)
    end
    return { d = tx_concat(parts, " "), rect = rect }
  end
  return false
end

local function tx_levels(tx, o, l, t, r, b)
  local res = {}
  if not (r > l and b > t) then
    for k = 1, o.n do
      res[k] = false
    end
    return res
  end
  local loops
  if o.blocky then
    loops = tx_blocky(tx, l, t, r, b, o)
  else
    loops = tx_exact(tx, l, t, r, b, tx_level_covers(o.n, o.banded)) or tx_smooth(tx, l, t, r, b, o)
  end
  for k = 1, o.n do
    res[k] = tx_drawing(loops[k], o.scale)
  end
  return res
end

local function tx_above(tx, o, thr, l, t, r, b)
  local loops = {}
  if r > l and b > t then
    if o.blocky then
      loops = tx_runs(tx, l, t, r, b, o.cell, 1, function(_, v)
        return v >= thr
      end)[1]
    else
      local exact = tx_exact(tx, l, t, r, b, { { thr } })
      if exact then
        loops = exact[1]
      else
        local xs, ys, vals = tx_sample(tx, l, t, r, b, o.cell)
        loops = tx_trace(xs, ys, vals, thr)
        for q = 1, #loops do
          loops[q] = tx_simplify(loops[q], o.tol)
        end
      end
    end
  end
  return tx_drawing(loops, o.scale) or { d = "", rect = false }
end

local function tx_key(tx)
  local r = tx.r
  if r.mix then
    return tx_fmt("%s(%.17g,%s,%s)", _G.tostring(r), tx.m, tx_key(tx.a), tx_key(tx.b))
  end
  if r.adjust then
    return tx_fmt("%s(%s)", _G.tostring(r), tx_key(tx.i))
  end
  return tx_fmt("%s|%.17g|%.17g|%.17g|%.17g|%.17g", _G.tostring(r), tx.sl, tx.sh, tx.t, tx.ox, tx.oy)
end

local function tx_forget(ol)
  if ol ~= tx_line then
    tx_line, tx_memo, tx_perms = ol, {}, {}
  end
end

function hk_tx_noise(r, ox, oy, t, scope, gl, gh, nseed, nid, kind, ol, b, s, sl, loops)
  tx_forget(ol)
  local l, h = hk_seed(scope, gl, gh, nseed, nid, kind, ol, b, s, sl, loops)
  return { r = r, p = tx_perm(l, h), ox = ox, oy = oy, t = t, sl = l, sh = h }
end

function hk_tx_noise_e(r, ox, oy, t, scope, gl, gh, nseed, nid, e)
  tx_forget(e.ol)
  local l, h = hk_seed_core(scope, gl, gh, nseed, nid, e.kind, e.ol, e.syl + 1, e.ch + 1, e.furi + 1, e.loops)
  return { r = r, p = tx_perm(l, h), ox = ox, oy = oy, t = t, sl = l, sh = h }
end

function hk_tx_pattern(r, ox, oy)
  return { r = r, ox = ox, oy = oy, t = 0, sl = 0, sh = 0 }
end

function hk_tx_mix(r, m, a, b)
  return { r = r, m = m, a = a, b = b }
end

function hk_tx_adjust(r, i)
  return { r = r, i = i }
end

function hk_tx_sample(tx, x, y)
  return tx_at(tx, x, y)
end

function hk_tx_region(l, t, r, b, pad)
  return floor(l - pad), floor(t - pad), ceil(r + pad), ceil(b + pad)
end

function hk_tx_open(region, kind, ol, s, pad)
  local l, r = floor(ol.left + 0.5), floor(ol.left + ol.width + 0.5)
  local ltop = floor(ol.top + 0.5)
  local t, b = ltop, floor(ol.bottom + 0.5)
  if region == 1 and kind ~= 0 then
    l, r = floor(ol.left + s.left + 0.5), floor(ol.left + s.right + 0.5)
    if kind == 3 then
      t, b = floor(ltop - s.height + 0.5), ltop
    end
  end
  return ceil(r + pad) > floor(l - pad) and ceil(b + pad) > floor(t - pad)
end

function hk_tx_levels(tx, o, ol, l, t, r, b)
  tx_forget(ol)
  local key = tx_fmt("%s|%s|%.17g|%.17g|%.17g|%.17g", tx_key(tx), _G.tostring(o), l, t, r, b)
  local hit = tx_memo[key]
  if not hit then
    hit = tx_levels(tx, o, l, t, r, b)
    tx_memo[key] = hit
  end
  return hit
end

function hk_tx_trace(tx, o, ol, thr, l, t, r, b)
  tx_forget(ol)
  local key = tx_fmt("T|%s|%s|%.17g|%.17g|%.17g|%.17g|%.17g", tx_key(tx), _G.tostring(o), thr, l, t, r, b)
  local hit = tx_memo[key]
  if not hit then
    hit = tx_above(tx, o, thr, l, t, r, b)
    tx_memo[key] = hit
  end
  return hit
end

function hk_tx_go(lv, j)
  tx_cur = lv
  local n, k = #lv, j
  while k <= n and not lv[k] do
    k = k + 1
  end
  if k > n then
    return j, j - 1
  end
  local last = n
  while not lv[last] do
    last = last - 1
  end
  return k, last
end

function hk_tx_rec(k)
  return tx_cur[k]
end

function hk_tx_clip(tag, rec, scale)
  if rec.rect then
    return "\\" .. tag .. "(" .. rec.rect .. ")"
  end
  if scale ~= 1 then
    return "\\" .. tag .. "(" .. scale .. "," .. rec.d .. ")"
  end
  return "\\" .. tag .. "(" .. rec.d .. ")"
end
end
