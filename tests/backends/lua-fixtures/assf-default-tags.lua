script_name = "ASSFoundation defaults"

aegisub.register_macro("Defaults", "", function(subs, sel)
    local LineCollection = require("a-mo.LineCollection")
    local ASS = require("l0.ASSFoundation")
    LineCollection(subs, sel):runCallback(function(_, line)
        local tags = ASS:parse(line):getDefaultTags().tags
        local x, y = tags.position:getTagParams()
        local _, _, right, bottom = tags.clip_rect:getTagParams()
        aegisub.log("%s", string.format("%s %g,%g clip %g,%g", line.text:gsub("{.-}", ""), x, y, right, bottom))
    end)
end)
