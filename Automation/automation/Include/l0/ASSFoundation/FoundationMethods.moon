return (createASSClass, Functional, LineCollection, Line, logger) ->
  {:list, :math, :string, :table, :unicode, :util, :re } = Functional

  msgs = {
    createLine: {
      badRef: "argument #2 (ref) must be a Line, LineCollection or %s object or nil; got a %s."
      badLine: "argument #1 (contents) must be a Line or %s object, a section or a table of sections, a raw line or line string, or nil; got a %s."
      missingCollection: "can only create a Line with a reference to a LineCollection, but none could be found."
    }

    getScriptInfo: {
      badSub: "can't get script info because no valid subtitles object was supplied or cached."
    }

    addStyle: {
      badSub: "no valid subtitles object was supplied or cached."
    }

    createTag: {
      badType: "argument #1 must be a string, got a %s."
      noSuchTag: "can't find tag with name '%s'"
    }

  }

  ASS = createASSClass "ASSFoundation"

  ASS.new = =>
    @cache = {}
    return @

  ASS.getTagNames = (ovrNames) =>
    if "string" == type ovrNames
      if name = @tagMap[ovrNames]
        return name
      ovrNames = {ovrNames}

    tagNames, t = {}, 1
    for name in *ovrNames
      ovrToTag = @tagNames[name]
      if ovrToTag and ovrToTag.n == 1
        tagNames[t] = ovrToTag[1]
      elseif ovrToTag
        tagNames, t = list.joinInto tagNames, ovrToTag
      elseif @tagMap[name]
        tagNames[t] = name
      t += 1

    return tagNames

  ASS.addStyle = (tagList, name, styleRef, sub) =>
    style = tagList\getStyleTable styleRef, name
    sub = assert type(sub) == "userdata" and sub.insert or tagList.contentRef.line.parentCollection.sub or @cache.lastSub,
      msgs.addStyle.badSub

    styles, s = {}
    for i, line in ipairs sub
      if line.class == "style"
        styles[line.name], s = line, i
      elseif s then break

    sub.insert s + 1, style
    styles[style.name], @cache.lastStyles = style, styles

  ASS.createTag = (name, ...) =>
    type_ = type name
    logger\assert type_ == "string", msgs.createTag.badType, type_

    tag = @tagMap[name]
    logger\assert tag, msgs.createTag.noSuchTag, name
    return tag.type {tagProps: tag.props, ...}

  local assSectionTypes
  ASS.createLine = (args) =>
    defaults, newLine = @defaults.line
    cnts, ref, useLineProps = args[1], args[2], args[3]

    ref = if "table" == type ref
      if ref.__class == Line
        ref.parentCollection
      elseif ref.class == @LineContents
        ref.line.parentCollection
      elseif ref.__class != LineCollection
        error msgs.createLine.badRef\format @LineContents.typeName, ref.typeName or "table"
    elseif ref != nil
      error msgs.createLine.badRef\format @LineContents.typeName, type ref

    if not cnts
      error msgs.createLine.badLine unless ref
      newLine = Line {}, ref, table.union defaults, args
      newLine\parse!

    elseif type(cnts) == "string"
      error msgs.createLine.missingCollection unless ref
      p, s, num = {}, {cnts\match "^Dialogue: (%d+),(.-),(.-),(.-),(.-),(%d*),(%d*),(%d*),(.-),(.-)$"}, tonumber

      if #s == 0
        p = util.copy defaults
        p.text = cnts
      else
        p.layer, p.start_time, p.end_time, p.style = num(s[1]), util.assTimecode2ms(s[2]), util.assTimecode2ms(s[3]), s[4]
        p.actor, p.margin_l, p.margin_r, p.margin_t, p.effect, p.text = s[5], num(s[6]), num(s[7]), num(s[8]), s[9], s[10]

      newLine = Line {}, ref, table.union args, p, defaults
      @parse newLine

    elseif type(cnts) != "table"
      error msgs.createLine.badLine\format @LineContents.typeName, type cnts

    elseif cnts.__class == Line
      -- Line objects will be copied and the ASSFoundation stuff committed and reparsed (full copy)
      ref = assert ref or cnts.parentCollection, msgs.createLine.missingCollection
      text = cnts.ASS and cnts.ASS\getString! or cnts.text
      newLine = Line cnts, ref, args
      newLine.text = text
      @parse newLine

    elseif cnts.class == @LineContents
      -- ASSLineContents object will be attached to the new line
      -- line properties other than the text will be taken either from the defaults or the current previous line
      ref = assert ref or cnts.parentCollection, msgs.createLine.missingCollection
      newLine = useLineProps and Line(cnts.line, ref, args) or Line {}, ref, table.union defaults, args
      newLine.ASS, cnts.ASS.line = cnts.ASS, newLine
      newLine\commit!

    else
      -- A new ASSLineContents object is created from the supplied sections and attached to a new Line
      cnts = {cnts} if cnts.class
      newLine = Line {}, ref, table.union defaults, args
      assSectionTypes = table.values @Section unless assSectionTypes  -- cache Section types list for performance

      for cnt in *cnts
        -- TODO: move into ASSLineContents:new()
        unless @instanceOf cnt, assSectionTypes
          error msgs.createLine.badLine\format @LineContents.typeName, cnt.typeName or type cnt
        ref or= if lc = @getParentLineContents!
          lc.line.parentCollection

      error msgs.createLine.missingCollection unless ref
      newLine.ASS = @.LineContents newLine, cnts
      newLine.ASS\commit!

    newLine\createRaw!
    return newLine

  ASS.getParentLineContents = (obj) =>
    return nil unless type(obj) == "table" and obj.class
    while obj
      return obj if obj.class == @LineContents
      obj = obj.parent

  ASS.getScriptInfo = (obj = @cache.lastSub) =>
    if type(obj) == "table" and obj.class
      lineContents = @getParentLineContents obj
      return lineContents and lineContents.scriptInfo, lineContents

    assert obj and type(obj) == "userdata" and obj.insert, msgs.getScriptInfo.badSub
    @cache.lastSub = obj
    return util.getScriptInfo obj

  local tagIndexTrie, tagIndexUnindexed, tagIndexMap

  isPrefixByte = (b) ->
    (b >= 97 and b <= 122) or (b >= 65 and b <= 90) or (b >= 48 and b <= 57)

  extractPrefix = (pattern) ->
    return nil unless pattern\byte(1) == 94 and pattern\byte(2) == 92
    len, i = #pattern, 3
    while i <= len
      b = pattern\byte i
      break unless isPrefixByte b
      nextByte = pattern\byte i + 1
      break if nextByte == 63 or nextByte == 42 or nextByte == 45
      i += 1
    return nil if i == 3
    pattern\sub 3, i - 1

  countCaptures = (pattern) ->
    count, i, len = 0, 1, #pattern
    while i <= len
      b = pattern\byte i
      if b == 37
        i += 2
      elseif b == 40
        count += 1
        i += 1
      else
        i += 1
    count

  sbyte, ssub, smatch, setmt = _G.string.byte, _G.string.sub, _G.string.match, setmetatable

  flattenMergedProps = (cls, props, sigName) ->
    merged = {}
    if cls and cls.__defProps
      merged[k] = v for k, v in pairs cls.__defProps
    for k, v in pairs props
      merged[k] = v
    merged.signature = sigName
    ks, vs, n = {}, {}, 0
    for k, v in pairs merged
      n += 1
      ks[n] = k
      vs[n] = v
    ks, vs, n, merged

  copyFlatProps = (ks, vs, n) ->
    t = {}
    for i = 1, n
      t[ks[i]] = vs[i]
    t

  isHexByte = (b) ->
    (b >= 48 and b <= 57) or (b >= 65 and b <= 70) or (b >= 97 and b <= 102)

  hexVal = (b) ->
    if b >= 48 and b <= 57 then b - 48
    elseif b >= 65 and b <= 70 then b - 55
    else b - 87

  scanNum = (str, start, len, allowMinus) ->
    i = start
    while i <= len
      b = sbyte str, i
      if (b >= 48 and b <= 57) or b == 46 or (allowMinus and b == 45)
        i += 1
      else
        break
    return nil if i == start
    val = tonumber ssub(str, start, i - 1)
    return nil unless val
    val, i - 1

  scanDigits = (str, start, len) ->
    i = start
    while i <= len
      b = sbyte str, i
      if b >= 48 and b <= 57
        i += 1
      else
        break
    return nil if i == start
    tonumber(ssub(str, start, i - 1)), i - 1

  detectFastKind = (tag, tagKey, prefix, pat) ->
    return 0 unless prefix
    cls = tag.type
    if cls == ASS.Number
      if pat == "^\\" .. prefix .. "([%d%.]+)"
        return 1
      elseif pat == "^\\" .. prefix .. "([%-%d%.]+)"
        return 2
      elseif pat == "^\\frz?([%-%d%.]+)"
        return 3
    elseif cls == ASS.Tag.Align and pat == "^\\an([1-9])"
      return 4
    elseif cls == ASS.Tag.String
      if pat == "^\\" .. prefix .. "([^\\}]+)"
        return 5
      elseif pat == "^\\" .. prefix .. "([^\\}]*)"
        return 12
    elseif cls == ASS.Hex and pat == "^\\" .. prefix .. "&H(%x%x?)&?"
      return 6
    elseif cls == ASS.Tag.Color and (pat == "^\\" .. prefix .. "&H%x-(%x%x)(%x%x)(%x%x)&?" or pat == "^\\" .. prefix .. "&H%x-(%x%x)(%x%x)(%x%x)&")
      return pat\byte(#pat) == 63 and 7 or 8
    elseif cls == ASS.Point and pat == "^\\" .. prefix .. "%(([%-%d%.]+),([%-%d%.]+)%)"
      return 9
    elseif cls == ASS.Tag.Fade and tagKey == "fade_simple" and pat == "^\\" .. prefix .. "%((%d+),(%d+)%)"
      return 10
    elseif cls == ASS.Tag.ClipRect and pat == "^\\" .. prefix .. "%(([%-%d%.]+),([%-%d%.]+),([%-%d%.]+),([%-%d%.]+)%)"
      return 11
    elseif cls == ASS.Tag.Transform
      if pat == "^\\t%(([%-%d%.]+),([%-%d%.]+),(\\.+)%)"
        return 13
      elseif pat == "^\\t%(([%-%d%.]+),([%-%d%.]+),([%d%.]+),(.+)%)"
        return 14
      elseif pat == "^\\t%(([%d%.]+),(\\.+)%)"
        return 15
      elseif pat == "^\\t%((\\.+)%)"
        return 16
    0

  buildTagIndex = (tagMap) ->
    trie, unindexed = {}, {}
    for tagKey, tag in pairs tagMap
      if tag.signatures
        for name, sig in pairs tag.signatures
          if sig.pattern
            ks, vs, n, merged = flattenMergedProps tag.type, tag.props, name
            prefix = extractPrefix sig.pattern
            fastKind = detectFastKind tag, tagKey, prefix, sig.pattern
            entry = {tag, name, sig.pattern, countCaptures(sig.pattern) > 7, tagKey, ks, vs, n, fastKind, prefix and #prefix + 2 or 0, merged}
            if prefix
              node = trie
              for i = 1, #prefix
                b = prefix\byte i
                child = node[b]
                unless child
                  child = {}
                  node[b] = child
                node = child
              entries = node[0]
              unless entries
                entries = {}
                node[0] = entries
              entries[#entries + 1] = entry
            else
              unindexed[#unindexed + 1] = entry
    tagIndexTrie, tagIndexUnindexed, tagIndexMap = trie, unindexed, tagMap
    unless getmetatable tagMap
      setmetatable tagMap, {
        __newindex: (t, k, v) ->
          rawset t, k, v
          tagIndexTrie = nil
      }

  tryFastMatch = (entry, str) ->
    kind = entry[9]
    return nil if kind == 0
    len = #str
    pos = entry[10]
    tag = entry[1]
    cls = tag.type
    ks, vs, n, merged = entry[6], entry[7], entry[8], entry[11]

    if kind == 1 or kind == 2 or kind == 3
      if kind == 3 and pos <= len and sbyte(str, pos) == 122
        pos += 1
      val, endPos = scanNum str, pos, len, kind != 1
      return nil unless val
      if merged.positive and val < 0 then return nil
      if merged.range and (val < merged.range[1] or val > merged.range[2]) then return nil
      if merged.integer and val % 1 != 0 then return nil
      val %= merged.mod if merged.mod
      val *= merged.scale if merged.scale and merged.scale != 1
      tag.props.signature = entry[2]
      return setmt({__tag: copyFlatProps(ks, vs, n), value: val}, cls), 1, endPos

    if kind == 4
      return nil if pos > len
      b = sbyte str, pos
      return nil if b < 49 or b > 57
      tag.props.signature = entry[2]
      return setmt({__tag: copyFlatProps(ks, vs, n), value: b - 48}, cls), 1, pos

    if kind == 5 or kind == 12
      i = pos
      while i <= len
        b = sbyte str, i
        break if b == 92 or b == 125
        i += 1
      return nil if kind == 5 and i == pos
      tag.props.signature = entry[2]
      return setmt({__tag: copyFlatProps(ks, vs, n), value: ssub(str, pos, i - 1)}, cls), 1, i - 1

    if kind == 6
      return nil if pos + 2 > len or sbyte(str, pos) != 38 or sbyte(str, pos + 1) != 72
      h1 = sbyte str, pos + 2
      return nil unless isHexByte h1
      val = hexVal h1
      endPos = pos + 2
      if endPos + 1 <= len and isHexByte sbyte(str, endPos + 1)
        endPos += 1
        val = val * 16 + hexVal sbyte(str, endPos)
      if endPos + 1 <= len and sbyte(str, endPos + 1) == 38
        endPos += 1
      tag.props.signature = entry[2]
      return setmt({__tag: copyFlatProps(ks, vs, n), value: val}, cls), 1, endPos

    if kind == 7 or kind == 8
      return nil if pos + 7 > len or sbyte(str, pos) != 38 or sbyte(str, pos + 1) != 72
      hStart = pos + 2
      hEnd = hStart
      while hEnd <= len and isHexByte sbyte(str, hEnd)
        hEnd += 1
      hEnd -= 1
      return nil if hEnd - hStart + 1 != 6
      endPos = hEnd
      if endPos + 1 <= len and sbyte(str, endPos + 1) == 38
        endPos += 1
      elseif kind == 8
        return nil
      bv = hexVal(sbyte(str, hStart)) * 16 + hexVal(sbyte(str, hStart + 1))
      gv = hexVal(sbyte(str, hStart + 2)) * 16 + hexVal(sbyte(str, hStart + 3))
      rv = hexVal(sbyte(str, hStart + 4)) * 16 + hexVal(sbyte(str, hStart + 5))
      tag.props.signature = entry[2]
      return setmt({__tag: copyFlatProps(ks, vs, n), r: ASS.Hex(rv), g: ASS.Hex(gv), b: ASS.Hex(bv)}, cls), 1, endPos

    if kind == 9
      return nil if pos > len or sbyte(str, pos) != 40
      v1, e1 = scanNum str, pos + 1, len, true
      return nil unless v1 and e1 + 1 <= len and sbyte(str, e1 + 1) == 44
      v2, e2 = scanNum str, e1 + 2, len, true
      return nil unless v2 and e2 + 1 <= len and sbyte(str, e2 + 1) == 41
      tag.props.signature = entry[2]
      return setmt({__tag: copyFlatProps(ks, vs, n), x: v1, y: v2}, cls), 1, e2 + 1

    if kind == 10
      return nil if pos > len or sbyte(str, pos) != 40
      v1, e1 = scanDigits str, pos + 1, len
      return nil unless v1 and e1 + 1 <= len and sbyte(str, e1 + 1) == 44
      v2, e2 = scanDigits str, e1 + 2, len
      return nil unless v2 and e2 + 1 <= len and sbyte(str, e2 + 1) == 41
      tag.props.signature = entry[2]
      return setmt({
        __tag: copyFlatProps(ks, vs, n)
        inDuration: ASS.Duration(v1)
        outDuration: ASS.Duration(v2)
        inStartTime: ASS.Time(math.nan)
        outStartTime: ASS.Time(math.nan)
        inAlpha: ASS.Hex(255)
        midAlpha: ASS.Hex(0)
        outAlpha: ASS.Hex(255)
      }, cls), 1, e2 + 1

    if kind == 11
      return nil if pos > len or sbyte(str, pos) != 40
      v1, e1 = scanNum str, pos + 1, len, true
      return nil unless v1 and e1 + 1 <= len and sbyte(str, e1 + 1) == 44
      v2, e2 = scanNum str, e1 + 2, len, true
      return nil unless v2 and e2 + 1 <= len and sbyte(str, e2 + 1) == 44
      v3, e3 = scanNum str, e2 + 2, len, true
      return nil unless v3 and e3 + 1 <= len and sbyte(str, e3 + 1) == 44
      v4, e4 = scanNum str, e3 + 2, len, true
      return nil unless v4 and e4 + 1 <= len and sbyte(str, e4 + 1) == 41
      t = copyFlatProps ks, vs, n
      inv = t.inverse or false
      t.inverse = inv
      t.name = inv and "iclip_rect" or "clip_rect"
      tag.props.signature = entry[2]
      return setmt({__tag: t, topLeft: ASS.Point(v1, v2), bottomRight: ASS.Point(v3, v4)}, cls), 1, e4 + 1

    if kind >= 13 and kind <= 16
      return nil if pos > len or sbyte(str, pos) != 40
      closePos = len
      while closePos > pos and sbyte(str, closePos) != 41
        closePos -= 1
      return nil if closePos <= pos
      local t1, t2, accel, bodyStart
      if kind == 13
        v1, e1 = scanNum str, pos + 1, closePos - 1, true
        return nil unless v1 and e1 + 1 < closePos and sbyte(str, e1 + 1) == 44
        v2, e2 = scanNum str, e1 + 2, closePos - 1, true
        return nil unless v2 and e2 + 1 < closePos and sbyte(str, e2 + 1) == 44
        bodyStart = e2 + 2
        return nil if bodyStart + 1 > closePos - 1 or sbyte(str, bodyStart) != 92
        t1, t2, accel = v1, v2, 1
      elseif kind == 14
        v1, e1 = scanNum str, pos + 1, closePos - 1, true
        return nil unless v1 and e1 + 1 < closePos and sbyte(str, e1 + 1) == 44
        v2, e2 = scanNum str, e1 + 2, closePos - 1, true
        return nil unless v2 and e2 + 1 < closePos and sbyte(str, e2 + 1) == 44
        v3, e3 = scanNum str, e2 + 2, closePos - 1, false
        return nil unless v3 and e3 + 1 < closePos and sbyte(str, e3 + 1) == 44
        bodyStart = e3 + 2
        return nil if bodyStart > closePos - 1
        t1, t2, accel = v1, v2, v3
      elseif kind == 15
        v1, e1 = scanNum str, pos + 1, closePos - 1, false
        return nil unless v1 and e1 + 1 < closePos and sbyte(str, e1 + 1) == 44
        bodyStart = e1 + 2
        return nil if bodyStart + 1 > closePos - 1 or sbyte(str, bodyStart) != 92
        t1, t2, accel = 0, 0, v1
      else
        bodyStart = pos + 1
        return nil if bodyStart + 1 > closePos - 1 or sbyte(str, bodyStart) != 92
        t1, t2, accel = 0, 0, 1
      body = ssub str, bodyStart, closePos - 1
      innerTags = ASS.Parser.Sections\parseTags body
      innerSec = setmt {__tag: {}, tags: innerTags}, ASS.Section.Tag
      for j = 1, #innerTags
        innerTags[j].parent = innerSec
      accObj = ASS.Number accel
      accObj.__tag.positive = true
      tag.props.signature = entry[2]
      return setmt({
        __tag: copyFlatProps(ks, vs, n)
        tags: innerSec
        accel: accObj
        startTime: ASS.Time(t1)
        endTime: ASS.Time(t2)
      }, cls), 1, closePos

    nil

  matchEntries = (tagMap, str, entries) ->
    for i = 1, #entries
      entry = entries[i]
      if tagMap[entry[5]] != entry[1]
        tagIndexTrie = nil
        continue
      if entry[9] != 0
        fastTag, fStart, fEnd = tryFastMatch entry, str
        return fastTag, fStart, fEnd if fastTag
      if entry[4]
        res = {str\find entry[3]}
        if #res > 0
          start, end_ = table.remove(res, 1), table.remove(res, 1)
          tag = entry[1]
          tag.props.signature = entry[2]
          return tag.type({raw: res, tagProps: tag.props, tagPropsK: entry[6], tagPropsV: entry[7], tagPropsN: entry[8]}), start, end_
      else
        start, end_, c1, c2, c3, c4, c5, c6, c7 = str\find entry[3]
        if start
          tag = entry[1]
          tag.props.signature = entry[2]
          raw = if c1 == nil
            {}
          elseif c2 == nil
            {c1}
          elseif c3 == nil
            {c1, c2}
          elseif c4 == nil
            {c1, c2, c3}
          elseif c5 == nil
            {c1, c2, c3, c4}
          elseif c6 == nil
            {c1, c2, c3, c4, c5}
          elseif c7 == nil
            {c1, c2, c3, c4, c5, c6}
          else
            {c1, c2, c3, c4, c5, c6, c7}
          return tag.type({raw: raw, tagProps: tag.props, tagPropsK: entry[6], tagPropsV: entry[7], tagPropsN: entry[8]}), start, end_
    return nil

  -- HikariSub (#1706): index tagMap signatures by mandatory literal prefix instead of scanning all 56 patterns per tag.
  ASS.getTagFromString = (str) =>
    if not tagIndexTrie or tagIndexMap != @tagMap
      buildTagIndex @tagMap

    -- all tags with starting brackets must have at least one closing bracket
    -- for us to be able to freely move them around
    paren = str\find "(", 1, true
    if paren
      closeParen = str\find ")", paren + 1, true
      if not closeParen or str\find "(", paren + 1, true
        str = str\gsub "%(([^)]*)%)?", "(%1)"

    if str\byte(1) == 92
      node = tagIndexTrie
      depth = 0
      local m1, m2, m3, m4
      i, len = 2, #str
      while i <= len
        node = node[str\byte i]
        break unless node
        entries = node[0]
        if entries
          depth += 1
          if depth == 1 then m1 = entries
          elseif depth == 2 then m2 = entries
          elseif depth == 3 then m3 = entries
          else m4 = entries
        i += 1

      if depth > 0
        if m4
          tag, start, end_ = matchEntries @tagMap, str, m4
          return tag, start, end_ if tag
        if m3
          tag, start, end_ = matchEntries @tagMap, str, m3
          return tag, start, end_ if tag
        if m2
          tag, start, end_ = matchEntries @tagMap, str, m2
          return tag, start, end_ if tag
        if m1
          tag, start, end_ = matchEntries @tagMap, str, m1
          return tag, start, end_ if tag

    if #tagIndexUnindexed > 0
      tag, start, end_ = matchEntries @tagMap, str, tagIndexUnindexed
      return tag, start, end_ if tag

    tagType = @tagMap[str\byte(1) == 92 and "unknown" or "junk"]
    return @.Tag.Unknown({str, tagProps: tagType.props}), 1, #str

  ASS.getTagsNamesFromProps = (props) =>
    names, n = {}, 1
    for name, tag in pairs @tagMap
      continue unless tag.props
      propMatch = true

      for k, v in pairs props
        if tag.props[k] != v
          propMatch = false
          break

      if propMatch
        names[n], n = name, n+1

    return names

  ASS.instanceOf = (val, classes, filter, includeCompatible) =>
    return false if type(val) != "table" or not val.class -- not an ASSFoundation class

    if classes == nil
      -- return class name and compatible classes if requested
      return val.class, includeCompatible and table.keys val.compatible

    classes = {classes} if type(classes) != "table" or classes.instanceOf

    if type(filter) == "table"
      filter = if filter.instanceOf
        {[filter]: true}
      elseif #filter > 0
        list.makeSet filter

    for cls in *classes
      return cls if (val.class == cls or includeCompatible and val.compatible[cls]) and (not filter or filter[cls])

    return false

  ASS.parse = (line) =>
    line.ASS = ASS.Parser.LineText\getLineContents line
    return line.ASS

  -- DEPRECATED, do not use
  ASS.mapTag = (name) =>
    type_ = type name
    logger\assert type_ == "string", msgs.createTag.badType, type_

    tag = @tagMap[name]
    logger\assert tag, msgs.createTag.noSuchTag, name
    return tag

  return ASS
