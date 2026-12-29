script_name = "Big file"

aegisub.register_macro("Raw", "", function(subs)
    for i = 1, #subs do
        local l = subs[i]
        if l.class == "dialogue" then
            aegisub.log(l.raw .. "\n")
        end
    end
end)
