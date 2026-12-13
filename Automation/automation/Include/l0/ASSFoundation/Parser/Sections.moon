return (ASS, ASSFInst, yutilsMissingMsg, createASSClass, Functional, LineCollection, Line, logger, SubInspector, Yutils) ->
  {:list, :math, :string, :table, :unicode, :util, :re } = Functional

  class Sections
    sbyte, sfind, ssub, setmt = _G.string.byte, _G.string.find, _G.string.sub, setmetatable

    @getTagOrCommentSection = (rawTags) =>
      tags = @parseTags rawTags
      n = #tags
      return ASS.Section.Comment rawTags if n == 0 and #rawTags > 0

      tagSection = setmt {__tag: {}, tags: tags}, ASS.Section.Tag
      for i = 1, n
        tags[i].parent = tagSection
      return tagSection

    @parseTags = (rawTags) =>
      tags, t = {}, 1
      len = #rawTags
      return tags if len == 0

      i = sfind rawTags, "\\", 1, true
      while i
        j = i + 1
        while j <= len
          b = sbyte rawTags, j
          break if b == 92 or b == 40
          j += 1
        if j == i + 1
          i = sfind rawTags, "\\", j, true
          continue

        nextIdx = j
        if j <= len and sbyte(rawTags, j) == 40 and j + 1 <= len and sbyte(rawTags, j + 1) != 41
          k = j + 1
          while k <= len and sbyte(rawTags, k) != 41
            k += 1
          if k <= len and sbyte(rawTags, k) == 41
            k += 1
          while k <= len and sbyte(rawTags, k) != 92
            k += 1
          nextIdx = k

        match = ssub rawTags, i, nextIdx - 1
        tag, _, last = ASS\getTagFromString match
        tags[t] = tag
        t += 1

        -- comments inside tag sections are read into ASS.Tag.Unknowns
        if last < #match
          afterStr = ssub match, last + 1
          tags[t] = ASS\createTag sbyte(afterStr, 1)==92 and "unknown" or "junk", afterStr
          t += 1

        i = if nextIdx <= len and sbyte(rawTags, nextIdx) == 92
          nextIdx
        else
          sfind rawTags, "\\", nextIdx, true

      return tags
