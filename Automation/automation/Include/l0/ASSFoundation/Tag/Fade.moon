return (ASS, ASSFInst, yutilsMissingMsg, createASSClass, Functional, LineCollection, Line, logger, SubInspector, Yutils) ->
  {:list, :math, :string, :table, :unicode, :util, :re} = Functional

  Fade = createASSClass "Tag.Fade", ASS.Tag.Base,
    {"inDuration", "outDuration", "inStartTime", "outStartTime", "inAlpha", "midAlpha", "outAlpha"},
    {ASS.Duration, ASS.Duration, ASS.Time, ASS.Time, ASS.Hex, ASS.Hex, ASS.Hex}

  Fade.new = (args) =>
    @readProps args
    if type(args) == "table" and type(args.raw) == "table" and @__tag.name == "fade_simple"
      r = args.raw
      d1 = r[1] == nil and 0 or tonumber r[1]
      d2 = r[2] == nil and 0 or tonumber r[2]
      if d1 and d2 and d1 >= 0 and d2 >= 0
        @inDuration = ASS.Duration d1
        @outDuration = ASS.Duration d2
        @inStartTime = ASS.Time math.nan
        @outStartTime = ASS.Time math.nan
        @inAlpha = ASS.Hex 255
        @midAlpha = ASS.Hex 0
        @outAlpha = ASS.Hex 255
        return @

    if args.raw and @__tag.name == "fade" -- \fade(<a1>,<a2>,<a3>,<t1>,<t2>,<t3>,<t4>)
      a, r, num = {}, args.raw, tonumber
      a[1], a[2], a[3], a[4] = num(r[5])-num(r[4]), num(r[7])-num(r[6]), r[4], r[6]
      -- avoid having alpha values automatically parsed as hex strings
      a[5], a[6], a[7] = num(r[1]), num(r[2]), num(r[3])
      args.raw = a

    inDuration, outDuration, inStartTime, outStartTime, inAlpha, midAlpha, outAlpha = unpack @getArgs args,
      {0, 0, math.nan, math.nan, 255, 0, 255}, true

    @inDuration = if type(inDuration) == "number" and inDuration >= 0 then ASS.Duration(inDuration) else ASS.Duration {inDuration}
    @outDuration = if type(outDuration) == "number" and outDuration >= 0 then ASS.Duration(outDuration) else ASS.Duration {outDuration}
    @inStartTime = if type(inStartTime) == "number" then ASS.Time(inStartTime) else ASS.Time {inStartTime}
    @outStartTime = if type(outStartTime) == "number" then ASS.Time(outStartTime) else ASS.Time {outStartTime}
    @inAlpha = if type(inAlpha) == "number" and inAlpha >= 0 and inAlpha <= 255 then ASS.Hex(inAlpha) else ASS.Hex {inAlpha}
    @midAlpha = if type(midAlpha) == "number" and midAlpha >= 0 and midAlpha <= 255 then ASS.Hex(midAlpha) else ASS.Hex {midAlpha}
    @outAlpha = if type(outAlpha) == "number" and outAlpha >= 0 and outAlpha <= 255 then ASS.Hex(outAlpha) else ASS.Hex {outAlpha}

    return @

  Fade.getTagParams = =>
    if @__tag.name == "fade_simple"
      return @inDuration\getTagParams!, @outDuration\getTagParams!

    t1, t3 = @inStartTime\getTagParams!, @outStartTime\getTagParams!
    inDuration, outDuration = @inDuration\getTagParams!, @outDuration\getTagParams!
    t2 = t1 + inDuration
    t4 = t3 + outDuration
    @checkPositive inDuration, outDuration
    return @inAlpha\getTagParams!, @midAlpha\getTagParams!, @outAlpha\getTagParams!, t1, math.max(t2, t1), t3, math.max(t4, t3)

  -- TODO: add method to convert between fades by supplying a line duration

  return Fade
