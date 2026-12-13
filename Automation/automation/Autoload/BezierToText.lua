--Bezier Curve Imposition by an eer?, with fixes by Bakura. No licence is stated; bundled with credit to its authors.
--Script Usage: Make a Bezier curve in aeigsub using the clip drawing function.
--The Curve can not consist of more than one line.
--Example Line: "{\clip(m 0 300 b 0 0 300 0 300 300)}It really works!"

include("karaskel.lua")

script_name = "Bezier Curve Imposition"
script_description = "An effect to impose text onto a Bezier curve"
script_author = "an eer? & Bakura; Thai support by Jibrill"
script_version = "1.1"

local ffi = require("ffi")
local graphemes = unicode.graphemes
local sbyte = string.byte
local ssub = string.sub
local atan = math.atan
local pi = math.pi
local sqrt = math.sqrt
local sformat = string.format

local function first_grapheme(text)
	local b1 = sbyte(text, 1)
	if b1 and b1 < 128 and b1 ~= 13 then
		local b2 = sbyte(text, 2)
		if not b2 or b2 < 128 then
			return ssub(text, 1, 1)
		end
	end
	return graphemes(text)()
end

local function continues_grapheme(base, cluster)
	local b1 = sbyte(base, 1)
	local c1 = sbyte(cluster, 1)
	if b1 and b1 < 128 and b1 ~= 13 and c1 and c1 < 128 then
		return false
	end
	return #first_grapheme(base .. cluster) > #base
end

local curve_n = 10000
local curve_t = ffi.new("double[10001]")
local curve_u1 = ffi.new("double[10001]")
local curve_u2 = ffi.new("double[10001]")
local curve_t2 = ffi.new("double[10001]")
local curve_u3 = ffi.new("double[10001]")
local curve_t3 = ffi.new("double[10001]")
local curve_x = ffi.new("double[10001]")
local curve_y = ffi.new("double[10001]")
local basis_built = 0
local curve_built = 0

out={}
b_p = {}
b_t = curve_t
b_x_c = curve_x
b_y_c = curve_y
hasClip = false

function Bezier_impose(subs,sel)
    local meta, styles = karaskel.collect_head(subs)
	out = {}
	b_p = {}
	curve_built = 0
	hasClip = false
	process_Bezier(subs, styles, meta, sel)
end


function do_fx(meta, line)
	local lastchar = ""
	local arc,g,u = 0,1,1
	if not hasClip then
		local clip = ""
		line.text = string.gsub(line.text, "\\i?clip%([^%)]+%)",
			function(clp)
				hasClip = true
				clip = clp
				return ""
			end
		)
		if not hasClip then
			error("Script needs clip with one Bezier curve to work.")
		end
		
		
		for v in clip:gmatch("%d+") do --Gets the Bezier points from the script. 
			b_p[u] = tonumber(v)
			u = u + 1
		end
		curve_built = 0
	end

	local blockSplit = false
	local x = line.xL
	local y = line.yR
	arc = x
	local linetext = string.gsub(line.text, "\\frz?([0-9.-]+)", "")
	local linetags = ""
	local tagParts = {}
	local tagDirty = false
	local pos = 1
	local glyph, glyphLine, glyphTags

	local width_cache = {}
	local text_extents = aegisub.text_extents
	local styleref = line.styleref
	local function char_width(c)
		local w = width_cache[c]
		if w == nil then
			w = text_extents(styleref, c)
			width_cache[c] = w
		end
		return w
	end

	local x_c, y_c, t_arr = curve_x, curve_y, curve_t
	local u1_arr, u2_arr, t2_arr, u3_arr, t3_arr = curve_u1, curve_u2, curve_t2, curve_u3, curve_t3
	local p1, p2, p3, p4, p5, p6, p7, p8 = b_p[1], b_p[2], b_p[3], b_p[4], b_p[5], b_p[6], b_p[7], b_p[8]
	local prev_x, prev_y = 0, 0
	if basis_built < 1 then
		local t = .0001
		local u1 = 1 - t
		t_arr[1] = t
		u1_arr[1] = u1
		u2_arr[1] = u1 * u1
		t2_arr[1] = t * t
		u3_arr[1] = u1^3
		t3_arr[1] = t^3
		basis_built = 1
	end
	if curve_built == 0 then
		local t, u1, u2, t2, u3, t3 = t_arr[1], u1_arr[1], u2_arr[1], t2_arr[1], u3_arr[1], t3_arr[1]
		prev_x = u3*p1 + 3*t*p3*u2 + 3*t2*p5*u1 + p7*t3
		prev_y = u3*p2 + 3*t*p4*u2 + 3*t2*p6*u1 + p8*t3
		x_c[1] = prev_x
		y_c[1] = prev_y
		curve_built = 1
	else
		prev_x = x_c[1]
		prev_y = y_c[1]
	end
	local rad_to_deg = -(180 / pi)

	while pos <= #linetext do
		local b = sbyte(linetext, pos)
		local cw = b < 128 and 1 or (b < 224 and 2 or (b < 240 and 3 or 4))
		local char
		if not block and b < 128 and b ~= 13 and b ~= 123 and b ~= 125 then
			local b2 = sbyte(linetext, pos + 1)
			if not b2 or b2 < 128 then
				char = ssub(linetext, pos, pos)
			else
				local runEnd = linetext:find("[{}\\]", pos + 1) or #linetext + 1
				char = first_grapheme(ssub(linetext, pos, runEnd - 1))
			end
		else
			char = ssub(linetext, pos, pos + cw - 1)
			if not block and char ~= "{" and char ~= "}" then
				local runEnd = linetext:find("[{}\\]", pos + 1) or #linetext + 1
				char = first_grapheme(ssub(linetext, pos, runEnd - 1))
			end
		end
		local split = (lastchar == "\\" and (char == "N" or char == "n" or char == "h"))
		if char == "{" then
			block = true
			tagParts[#tagParts + 1] = char
			tagDirty = true
		elseif char == "}" then
			block = false
			tagParts[#tagParts + 1] = char
			tagDirty = true
		elseif not block and not split and not blockSplit and char ~= " " and glyph and continues_grapheme(glyph, char) then
			if tagDirty then
				linetags = table.concat(tagParts)
				tagDirty = false
			end
			glyph = glyph .. char
			glyphLine.text = string.gsub(glyphLine.text .. linetags:sub(glyphTags + 1) .. char, "}{", "")
			glyphTags = #linetags
			x = x + char_width(char)
		elseif not block and not split and not blockSplit and char ~= " " then
			local width = char_width(char)
			x = x + (width / 2)
			--sums the arc lenght of the Bezier curve untill it reaches a letter.
			while true do
				g = g + 1
				if g > curve_n then
					error("Text width is larger than Bezier.\nMake larger Bezier or make text smaller")
				end
				local cx, cy
				if g > curve_built then
					if g > basis_built then
						local t = .0001 * g
						local u1 = 1 - t
						t_arr[g] = t
						u1_arr[g] = u1
						u2_arr[g] = u1 * u1
						t2_arr[g] = t * t
						u3_arr[g] = u1^3
						t3_arr[g] = t^3
						basis_built = g
					end
					local t, u1, u2, t2, u3, t3 = t_arr[g], u1_arr[g], u2_arr[g], t2_arr[g], u3_arr[g], t3_arr[g]
					cx = u3*p1 + 3*t*p3*u2 + 3*t2*p5*u1 + p7*t3
					cy = u3*p2 + 3*t*p4*u2 + 3*t2*p6*u1 + p8*t3
					x_c[g] = cx
					y_c[g] = cy
					curve_built = g
				else
					cx = x_c[g]
					cy = y_c[g]
				end
				local ddx = cx - prev_x
				local ddy = cy - prev_y
				prev_x = cx
				prev_y = cy
				arc = sqrt(ddx * ddx + ddy * ddy) + arc
				if x < arc then
					break
				end
			end


			--The derivative of the Bezier cruve, used to find the slope of the Bezier curve.
			local tg = t_arr[g]
			local tg2 = tg * tg
			local dx = 3*(-tg2+2*tg-1)*p1+3*(3*tg2-4*tg+1)*p3+3*(-3*tg2+2*tg)*p5+3*tg2*p7
			local dy = 3*(-tg2+2*tg-1)*p2+3*(3*tg2-4*tg+1)*p4+3*(-3*tg2+2*tg)*p6+3*tg2*p8

			--Finds the angle of the slope.
			local theta
			if dx < 0 then
				theta = pi+atan(dy/dx)
			else
				theta = atan(dy/dx)
			end

			if tagDirty then
				linetags = table.concat(tagParts)
				tagDirty = false
			end
			--Creates lines.
			l = result()
			local body = sformat("{\\an2\\pos(%5.5f,%5.5f)\\frz%5.3f}%s", prev_x, prev_y, theta*rad_to_deg, char)
			if linetags == "" then
				l.text = body
			else
				l.text = string.gsub(linetags .. body, "}{", "")
			end
			glyph, glyphLine, glyphTags = char, l, #linetags

			
			x = x + (width / 2)
			
		else 
			if not block then
				local width = char_width(char)
				x = x + width
				glyph = nil
			end
				
			if block then
				tagParts[#tagParts + 1] = char
				tagDirty = true
			end
		end
		lastchar = char
		blockSplit = split
		pos = pos + #char
	end

end

function process_Bezier(subs, styles, meta, selected)
	local sel_count = #selected
	if sel_count == 0 then
		return
	end

	local commentPos = -1
	local i = selected[1]
	local orgI = i
	local selcounter = 1

	while i <= #subs and selcounter <= sel_count do
		local isSelected = (orgI == selected[selcounter])
		if isSelected then
			selcounter = selcounter + 1
		end
		orgI = orgI + 1

		if isSelected then
			aegisub.progress.task(sformat("Making gradient, line (%d / %d)", i, #subs))
			aegisub.progress.set((i - 1) / #subs * 100)
			if aegisub.progress.is_cancelled() then
				aegisub.log("break")
				break
			end
			local line = subs[i]
			if line.class == "dialogue" and not line.comment then
		
			--aegisub.log("go to if")
			if commentPos < 0 then
				commentPos = i
			end
			
			local has_extra = (line.extra ~= nil and next(line.extra) ~= nil) or line.text_translation ~= nil
			local l_layer, l_start, l_end, l_style, l_actor = line.layer, line.start_time, line.end_time, line.style, line.actor
			local l_ml, l_mr, l_mt, l_mb, l_effect = line.margin_l, line.margin_r, line.margin_t, line.margin_b, line.effect
			function result()
				if has_extra then
					lc = copy_line(line)
				else
					lc = {
						class = "dialogue",
						comment = false,
						layer = l_layer,
						start_time = l_start,
						end_time = l_end,
						style = l_style,
						actor = l_actor,
						margin_l = l_ml,
						margin_r = l_mr,
						margin_t = l_mt,
						margin_b = l_mb,
						effect = l_effect,
						text = "",
					}
				end
				out[#out + 1] = lc
				return lc
			end
			line.comment = true
			subs.insert(commentPos, line)
			line.comment = false
			i = i + 1
			commentPos = commentPos + 1
			if styles[line.style] then
				line.styleref = styles[line.style]
			else
				line.styleref = styles[1]
			end
			
			local marginr=(line.margin_r > 0) and line.margin_r or line.styleref.margin_r
			local marginl=(line.margin_l > 0) and line.margin_l or line.styleref.margin_l
			local margint=(line.margin_t > 0) and line.margin_t or line.styleref.margin_t
			local an = line.styleref.align
			local x = nil
			local y = nil
			local textwidth = 0
			local textheight = 0
			
			
			local linetext = line.text
			if linetext:find("\\an", 1, true) then
				linetext = linetext:gsub("\\an([0-9])",
				function(annum)
					an = tonumber(annum)
					return ""
				end)
			end
			if linetext:find("\\pos(", 1, true) then
				linetext = linetext:gsub("\\pos%(([0-9.-]+) ?, ?([0-9.-]+)%)",
				function(posx, posy)
					x = tonumber(posx)
					y = tonumber(posy)
					return ""
				end)
			end
			if linetext:find("\\move(", 1, true) then
				linetext = linetext:gsub("\\move%(([0-9.-]+) ?, ?([0-9.-]+) ?, ?([0-9.-]+) ?, ?([0-9.-]+)%)",
				function(posx, posy, posx1, posy1)
					x = tonumber(posx)
					y = tonumber(posy)
					return ""
				end)
				linetext = linetext:gsub("\\move%(([0-9.-]+) ?, ?([0-9.-]+) ?, ?([0-9.-]+) ?, ?([0-9.-]+) ?, ?([0-9.-]+) ?, ?([0-9.-]+)%)",
				function(posx, posy, posx1, posy1, t1, t2)
					x = tonumber(posx)
					y = tonumber(posy)
					return ""
				end)
			end
			line.text = linetext

			textWithoutSplit = linetext
			hasDrawing = false
			drawingText = ""
			if textWithoutSplit:find("\\p", 1, true) then
				repeat
					a, b, p, toendbracket, rest = string.find(textWithoutSplit, "\\p([0-9]+)([^}]*)}(.*)")
					if p ~= nil then
						textWithoutSplit = rest
						local pnum = tonumber(p)
						if pnum > 0 then
							drawingText = drawingText .. rest
						else
							a, b, before = string.find(textWithoutSplit, "{(.-)\\p0")
							drawingText = string.sub(drawingText, 1, a)
						end
						hasDrawing = true
					end
				until p == nil
			end

			local lineCount = 1
			local maxHeight = -1
			if textWithoutSplit:find("\\h", 1, true) then
				textWithoutSplit = string.gsub(textWithoutSplit, "\\h", " ")
			end

			local maxTextWidth = 0
			local has_font_tag = textWithoutSplit:find("\\f", 1, true) ~= nil
			local linestyle = has_font_tag and copy_line(line.styleref) or line.styleref
			local prevstyle = has_font_tag and copy_line(linestyle) or linestyle
			local first = true
			for beforeText, tagsBlock in string.gmatch(textWithoutSplit .. "{@}", "(.-){([^{}]*)}") do
				local isSplit = tagsBlock == "\\N" or tagsBlock == "\\n"
				if has_font_tag and tagsBlock ~= "" and tagsBlock ~= "@" and not isSplit then
					for fs in string.gmatch(tagsBlock .. "\\", "\\fs([0-9.]+)") do
						linestyle.fontsize = fs
					end
					for fscx in string.gmatch(tagsBlock .. "\\", "\\fscx([0-9.]+)") do
						linestyle.scale_x = fscx
					end
					for fscy in string.gmatch(tagsBlock .. "\\", "\\fscy([0-9.]+)") do
						linestyle.scale_y = fscy
					end
					for fn in string.gmatch(tagsBlock .. "\\", "\\fn([^\\}]+)") do
						linestyle.fontname = fn
					end
					for fsp in string.gmatch(tagsBlock .. "\\", "\\fsp([0-9.-]+)") do
						linestyle.spacing = fsp
					end
					if first then
						line.styleref = copy_line(linestyle)
					end
				end

				if beforeText ~= "" then
					partLineWidth, partLineHeight, td, te = aegisub.text_extents(prevstyle, beforeText)
					textwidth = textwidth + partLineWidth
					if isSplit and maxTextWidth < textwidth then
						maxTextWidth = textwidth
						textwidth = 0
					end
					if maxHeight < partLineHeight then
						maxHeight = partLineHeight
					end
				end
				if has_font_tag then
					prevstyle = copy_line(linestyle)
				end
			end
			
			if maxTextWidth > 0 then
				textwidth = maxTextWidth
			end
			if maxHeight > 0 then
				textheight = maxHeight
			end
			
			local drawingMinX = 0
			local drawingMinY = 0
			local drawingMaxX = 0
			local drawingMaxY = 0
			
			if hasDrawing then
				if drawingText == "" then
					hasDrawing = false
					aegisub.log("Line has empty drawing")
				else
					drawingMinX, drawingMinY, drawingMaxX, drawingMaxY = getVectorDrawingsBoundaries(drawingText)
					
					textwidth = textwidth + drawingMaxX - drawingMinX
					textheight = textheight + drawingMaxY - drawingMinY
					
					--aegisub.log("values %s, %s, %s, %s, %s, %s", drawingMinX, drawingMinY, drawingMaxX, drawingMaxY, textwidth, textheight)
					
				end
			end
			
			
			--orgx = 0
			--orgy = 0
			if x == nil then
				if an % 3 == 1 then
					x = marginl
					line.pos_x = x
				elseif an % 3 == 2 then
					x = (meta.res_x - textwidth) / 2
					line.pos_x = meta.res_x / 2
				else
					x = (meta.res_x - textwidth) - marginr
					line.pos_x = meta.res_x - marginr
				end

				if math.floor(an / 3.1) == 0 then
					y = meta.res_y - margint
					line.pos_y = y
				elseif math.floor(an/3.1) == 1 then
					y = (meta.res_y / 2) + (textheight / 2)
					line.pos_y = (meta.res_y / 2)
				elseif math.floor(an/3.1) == 2 then
					y = margint + textheight
					line.pos_y = margint
				end
			else
				line.pos_x = x
				line.pos_y = y
				if an % 3 == 2 then
					x = x - (textwidth / 2)
				elseif an % 3 == 0 then
					x = x - textwidth
				end
				if math.floor(an / 3.1) == 2 then
					y = y + textheight
				elseif math.floor(an / 3.1) == 1 then
					y = y + (textheight / 2)
				end
			end	
			
			if y ~= nil then
				if math.floor(an / 3.1) == 2 then
					drawingMaxY = drawingMaxY + y
					drawingMinY = drawingMinY + y
				elseif math.floor(an / 3.1) == 1 then
					drawingMaxY = drawingMaxY + (y - (textheight / 2))
					drawingMinY = drawingMinY + (y - (textheight / 2))
				else
					drawingMaxY = drawingMaxY + (y - textheight)
					drawingMinY = drawingMinY + (y - textheight)
				end
			end
					
			line.height = textheight
			line.y = y - (line.height / 2)
			line.i = i
			line.width = textwidth
			line.x = x + (line.width / 2)
			line.xL = hasDrawing and drawingMinX + x or x
			line.xR = hasDrawing and drawingMaxX + x or  line.xL + line.width
			line.yL = hasDrawing and drawingMinY or y - line.height
			line.yR = hasDrawing and drawingMaxY or y
			line.an = an
			line.has_drawing = hasDrawing
			line.text_stripped = line.text:gsub("\\{([^}}]*)}","")
			--aegisub.log("measures x %s, y %s, xL %s, yL %s, xR %s, yR %s", line.x, line.y, line.xL, line.yL, line.xR, line.yR)
			--out
			subs.delete(i)
			i = i - 1
			
			--aegisub.log("process gradient")
			do_fx(meta, line)
			--aegisub.log(string.format("process gradient out table %d", #out))
			if #out > 0 then
				local n_out = #out
				for s = 1, n_out, 64 do
					local e = s + 63
					if e > n_out then e = n_out end
					subs.insert(i + s, unpack(out, s, e))
				end
				i = i + n_out
				out = {}
			end
			end
		end
		i = i + 1
	end
end

function getVectorDrawingsBoundaries(text)
	local drawing = text .. " "
	local minX = 10000000
	local minY = 10000000
	local maxX = -10000000
	local maxY = -10000000
	
	for i = 1, 10000000 do
		a, b, before, drawx, drawy, rest = string.find(drawing, "(.-)([0-9.-]+) ([0-9.-]+)(.*)")
		drawing = rest
		if drawx == nil or rest == nil then
			if rest ~= nil and string.match(rest, "[0-9.-]") ~= nil then
				error("Unpaired draw points\n")
				return nil
			end
			break
		end
		if string.match(before, "[0-9.-]") ~= nil then
			error("Bad drawing in: " .. before .. " " .. drawx .. " " .. drawy .. " " .. rest .. "\n")
			return nil
		end
		--aegisub.log("cl" .. drawx .. " " .. drawy .. " before " .. before .. "\n")
		local dx = tonumber(drawx)
		local dy = tonumber(drawy)
		if minX > dx then
			minX = dx
		end
		if minY > dy then
			minY = dy
		end
		if maxX < dx then
			maxX = dx
		end
		if maxY < dy then
			maxY = dy
		end
	end
	return minX, minY, maxX, maxY
end

aegisub.register_macro("Bezier", "Impose test onto a Bezier curve", Bezier_impose)
