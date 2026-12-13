local util = require("aegisub.util")
local Functional = require("l0.Functional");

return function (typeName, baseClasses, order, types, tagProps, compatibleClasses, customIndex)
    if not baseClasses or type(baseClasses)=="table" and baseClasses.instanceOf then
        baseClasses = {baseClasses}
    end
    local cls, compatibleClasses = {}, compatibleClasses or {}

    -- write base classes set and import class members
    cls.baseClasses = {}
    for i=1,#baseClasses do
        for k, v in pairs(baseClasses[i]) do
            cls[k] = v
        end
        cls.baseClasses[baseClasses[i]] = true
    end

    -- object constructor
    setmetatable(cls, {
    __call = function(cls, ...)
        local tag = {}
        local n = cls._defN
        if n > 0 then
            local ks, vs = cls._defK, cls._defV
            for i = 1, n do
                tag[ks[i]] = vs[i]
            end
        end
        local self = setmetatable({__tag = tag}, cls)
        self:new(...)
        return self
    end})

    cls.__index = customIndex and customIndex or cls
    cls.instanceOf, cls.typeName, cls.class = {[cls] = true}, typeName, cls
    cls.__meta__ = {order = order, types = types, orderSet = order and Functional.list.makeSet(order) or nil}
    cls.__defProps = Functional.table.union(tagProps or {}, cls.__defProps or {})
    local defK, defV, defN = {}, {}, 0
    for k, v in pairs(cls.__defProps) do
        defN = defN + 1
        defK[defN] = k
        defV[defN] = v
    end
    cls._defK, cls._defV, cls._defN = defK, defV, defN

    -- compatible classes
    cls.compatible = Functional.list.makeSet(compatibleClasses)
    -- set mutual compatibility in reference classes
    for i=1,#compatibleClasses do
        compatibleClasses[i].compatible[cls] = true
    end
    cls.compatible[cls] = true

    cls.getRawArgCnt = function(self)
        local cnt, meta = 0, self.__meta__
        if not meta.types then return 0 end
        for i=1,#meta.types do
            cnt = cnt + (type(meta.types[i])=="table" and meta.types[i].class and meta.types[i]:getRawArgCnt() or 1)
        end
        return cnt
    end
    cls.__meta__.rawArgCnt = cls:getRawArgCnt()

    return cls
end
