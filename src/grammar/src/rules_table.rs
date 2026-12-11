use crate::rules::Rule;

pub(crate) const GROUP_IDS: &[&str] = &[
    "properNouns",
    "initialisms",
    "closedCompounds",
    "phraseCorrections",
    "capitalizationAndCase",
    "punctuationAndSpacing",
    "numbersAndUnits",
    "pronounsAndPossession",
    "compoundsAndHyphenation",
    "spellingAndOrthography",
    "styleAndRedundancy",
    "grammarAndAgreement",
    "wordChoiceAndUsage",
    "regionalismsAndDialect",
    "miscellaneous",
];

pub(crate) const RULES: &[Rule] = &[
    Rule {
        name: "ABitOfPlural",
        group: 11,
        on: true,
    },
    Rule {
        name: "ACoupleMore",
        group: 10,
        on: true,
    },
    Rule {
        name: "ALittleOfPractice",
        group: 12,
        on: true,
    },
    Rule {
        name: "ALongTime",
        group: 6,
        on: true,
    },
    Rule {
        name: "AMeansToAnEnd",
        group: 12,
        on: true,
    },
    Rule {
        name: "AOkHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "APart",
        group: 14,
        on: true,
    },
    Rule {
        name: "ASomeTime",
        group: 11,
        on: true,
    },
    Rule {
        name: "AWaysToGo",
        group: 12,
        on: true,
    },
    Rule {
        name: "AWhile",
        group: 14,
        on: true,
    },
    Rule {
        name: "AWholeOther",
        group: 12,
        on: true,
    },
    Rule {
        name: "AccuseOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "AdNauseam",
        group: 9,
        on: true,
    },
    Rule {
        name: "Addicting",
        group: 14,
        on: true,
    },
    Rule {
        name: "AdjectiveDoubleDegree",
        group: 11,
        on: true,
    },
    Rule {
        name: "AdjectiveOfA",
        group: 11,
        on: true,
    },
    Rule {
        name: "Ado",
        group: 3,
        on: true,
    },
    Rule {
        name: "AdvantageOf",
        group: 11,
        on: true,
    },
    Rule {
        name: "AfterAWhile",
        group: 11,
        on: true,
    },
    Rule {
        name: "AfterAll",
        group: 11,
        on: true,
    },
    Rule {
        name: "AfterLater",
        group: 14,
        on: true,
    },
    Rule {
        name: "AheadAnd",
        group: 12,
        on: true,
    },
    Rule {
        name: "AirToErr",
        group: 9,
        on: true,
    },
    Rule {
        name: "Ajar",
        group: 12,
        on: true,
    },
    Rule {
        name: "Akimbo",
        group: 12,
        on: true,
    },
    Rule {
        name: "Albeit",
        group: 9,
        on: true,
    },
    Rule {
        name: "AllHellBreakLoose",
        group: 14,
        on: true,
    },
    Rule {
        name: "AllIntentsAndPurposes",
        group: 14,
        on: true,
    },
    Rule {
        name: "AllOfASudden",
        group: 12,
        on: true,
    },
    Rule {
        name: "AllReady",
        group: 11,
        on: true,
    },
    Rule {
        name: "AllThatsAre",
        group: 11,
        on: true,
    },
    Rule {
        name: "AllThough",
        group: 9,
        on: true,
    },
    Rule {
        name: "AllWellAndGood",
        group: 12,
        on: true,
    },
    Rule {
        name: "AllowTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "Alongside",
        group: 12,
        on: true,
    },
    Rule {
        name: "AltarAlter",
        group: 12,
        on: true,
    },
    Rule {
        name: "AlzheimersDisease",
        group: 12,
        on: true,
    },
    Rule {
        name: "AmInTheMorning",
        group: 14,
        on: true,
    },
    Rule {
        name: "AmazonNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "Americas",
        group: 0,
        on: true,
    },
    Rule {
        name: "AmountsFor",
        group: 14,
        on: true,
    },
    Rule {
        name: "AnA",
        group: 14,
        on: true,
    },
    Rule {
        name: "AnAnother",
        group: 10,
        on: true,
    },
    Rule {
        name: "AnArmAndALeg",
        group: 3,
        on: true,
    },
    Rule {
        name: "AnalogAcousticBike",
        group: 12,
        on: false,
    },
    Rule {
        name: "AndIn",
        group: 14,
        on: true,
    },
    Rule {
        name: "AndSuch",
        group: 12,
        on: true,
    },
    Rule {
        name: "AndTheLike",
        group: 14,
        on: true,
    },
    Rule {
        name: "AnotherAn",
        group: 10,
        on: true,
    },
    Rule {
        name: "AnotherOnes",
        group: 11,
        on: true,
    },
    Rule {
        name: "AnotherThingComing",
        group: 14,
        on: true,
    },
    Rule {
        name: "AnotherThings",
        group: 11,
        on: true,
    },
    Rule {
        name: "AnotherThinkComing",
        group: 14,
        on: false,
    },
    Rule {
        name: "Anybody",
        group: 2,
        on: true,
    },
    Rule {
        name: "Anyhow",
        group: 2,
        on: true,
    },
    Rule {
        name: "Anywhere",
        group: 2,
        on: true,
    },
    Rule {
        name: "ApartFrom",
        group: 14,
        on: true,
    },
    Rule {
        name: "AppleNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "ArgumentToBeMade",
        group: 3,
        on: true,
    },
    Rule {
        name: "ArriveOnWeekday",
        group: 10,
        on: true,
    },
    Rule {
        name: "ArriveTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsComparedTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsEvidentBy",
        group: 11,
        on: true,
    },
    Rule {
        name: "AsFarAsICanTell",
        group: 1,
        on: true,
    },
    Rule {
        name: "AsFarAsIKnow",
        group: 1,
        on: true,
    },
    Rule {
        name: "AsFarBackAs",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsFollows",
        group: 11,
        on: true,
    },
    Rule {
        name: "AsHow",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsIUnderstandIt",
        group: 1,
        on: true,
    },
    Rule {
        name: "AsIfThough",
        group: 10,
        on: true,
    },
    Rule {
        name: "AsIsWithAnything",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsItHappens",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsLongAs",
        group: 11,
        on: true,
    },
    Rule {
        name: "AsMuchAs",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsOfCurrently",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsOfLately",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsOpposedTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "AsSoonAsPossible",
        group: 1,
        on: true,
    },
    Rule {
        name: "AsToInterrogative",
        group: 11,
        on: true,
    },
    Rule {
        name: "AskNoPreposition",
        group: 11,
        on: true,
    },
    Rule {
        name: "AspireTo",
        group: 11,
        on: true,
    },
    Rule {
        name: "AtAllCosts",
        group: 3,
        on: true,
    },
    Rule {
        name: "AtFaceValue",
        group: 12,
        on: true,
    },
    Rule {
        name: "AtLeasToLeast",
        group: 9,
        on: true,
    },
    Rule {
        name: "AtLestToLeast",
        group: 9,
        on: true,
    },
    Rule {
        name: "AtTheBestOfTimes",
        group: 12,
        on: true,
    },
    Rule {
        name: "AtTheEndOfTheDay",
        group: 12,
        on: true,
    },
    Rule {
        name: "AtTheExpenseOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "AtTheVeryLeast",
        group: 12,
        on: true,
    },
    Rule {
        name: "Audible",
        group: 12,
        on: true,
    },
    Rule {
        name: "Australia",
        group: 0,
        on: true,
    },
    Rule {
        name: "AvoidAndAlso",
        group: 10,
        on: true,
    },
    Rule {
        name: "AvoidContractions",
        group: 10,
        on: false,
    },
    Rule {
        name: "AvoidCurses",
        group: 12,
        on: true,
    },
    Rule {
        name: "AwaitFor",
        group: 3,
        on: true,
    },
    Rule {
        name: "AwareOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "AzureNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "BackInTheDay",
        group: 14,
        on: true,
    },
    Rule {
        name: "BackhandedCompliment",
        group: 9,
        on: true,
    },
    Rule {
        name: "BacklashBackslash",
        group: 12,
        on: true,
    },
    Rule {
        name: "Backplane",
        group: 2,
        on: true,
    },
    Rule {
        name: "BackwardEngineer",
        group: 11,
        on: true,
    },
    Rule {
        name: "BadRap",
        group: 12,
        on: true,
    },
    Rule {
        name: "BainBane",
        group: 3,
        on: true,
    },
    Rule {
        name: "BanTogether",
        group: 12,
        on: true,
    },
    Rule {
        name: "BareBones",
        group: 12,
        on: true,
    },
    Rule {
        name: "BareInMind",
        group: 12,
        on: true,
    },
    Rule {
        name: "BareWithMe",
        group: 12,
        on: true,
    },
    Rule {
        name: "BarelyUn",
        group: 12,
        on: true,
    },
    Rule {
        name: "BatedBreath",
        group: 12,
        on: true,
    },
    Rule {
        name: "BeAgree",
        group: 11,
        on: true,
    },
    Rule {
        name: "BeAllowed",
        group: 12,
        on: true,
    },
    Rule {
        name: "BeBiased",
        group: 12,
        on: true,
    },
    Rule {
        name: "BeConcerned",
        group: 12,
        on: true,
    },
    Rule {
        name: "BePrejudiced",
        group: 12,
        on: true,
    },
    Rule {
        name: "BeRightBack",
        group: 1,
        on: true,
    },
    Rule {
        name: "BeShocked",
        group: 12,
        on: true,
    },
    Rule {
        name: "BeWorried",
        group: 12,
        on: true,
    },
    Rule {
        name: "BeckAndCall",
        group: 12,
        on: true,
    },
    Rule {
        name: "BeenThere",
        group: 9,
        on: true,
    },
    Rule {
        name: "Beforehand",
        group: 11,
        on: true,
    },
    Rule {
        name: "BehindTheScenes",
        group: 14,
        on: true,
    },
    Rule {
        name: "BellowBelow",
        group: 14,
        on: true,
    },
    Rule {
        name: "BesideThePoint",
        group: 12,
        on: true,
    },
    Rule {
        name: "BestOfAllTime",
        group: 6,
        on: true,
    },
    Rule {
        name: "BestRegards",
        group: 9,
        on: true,
    },
    Rule {
        name: "BetterOffPhrase",
        group: 11,
        on: true,
    },
    Rule {
        name: "BetterOffServed",
        group: 12,
        on: true,
    },
    Rule {
        name: "BetterOffWith",
        group: 9,
        on: true,
    },
    Rule {
        name: "BewareOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "BlacklistWhitelist",
        group: 12,
        on: true,
    },
    Rule {
        name: "BlanketStatement",
        group: 12,
        on: true,
    },
    Rule {
        name: "BluRayHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "BoarderBorder",
        group: 12,
        on: true,
    },
    Rule {
        name: "Bollocks",
        group: 3,
        on: true,
    },
    Rule {
        name: "BoringWords",
        group: 10,
        on: false,
    },
    Rule {
        name: "Bought",
        group: 12,
        on: true,
    },
    Rule {
        name: "BrandBrandish",
        group: 12,
        on: true,
    },
    Rule {
        name: "Brutality",
        group: 12,
        on: true,
    },
    Rule {
        name: "BuiltIn",
        group: 8,
        on: true,
    },
    Rule {
        name: "ByAccident",
        group: 12,
        on: true,
    },
    Rule {
        name: "ByExtension",
        group: 12,
        on: true,
    },
    Rule {
        name: "ByOnesOwn",
        group: 12,
        on: true,
    },
    Rule {
        name: "ByTheBook",
        group: 12,
        on: true,
    },
    Rule {
        name: "ByTheWay",
        group: 1,
        on: true,
    },
    Rule {
        name: "Bypass",
        group: 2,
        on: true,
    },
    Rule {
        name: "CallItQuits",
        group: 12,
        on: true,
    },
    Rule {
        name: "CallThem",
        group: 12,
        on: true,
    },
    Rule {
        name: "CanBeSeen",
        group: 9,
        on: true,
    },
    Rule {
        name: "Canada",
        group: 0,
        on: true,
    },
    Rule {
        name: "Cant",
        group: 14,
        on: true,
    },
    Rule {
        name: "CantWay",
        group: 5,
        on: true,
    },
    Rule {
        name: "CapitalizeOn",
        group: 11,
        on: true,
    },
    Rule {
        name: "CapitalizePersonalPronouns",
        group: 4,
        on: true,
    },
    Rule {
        name: "CaseInPoint",
        group: 9,
        on: true,
    },
    Rule {
        name: "CaseSensitive",
        group: 5,
        on: true,
    },
    Rule {
        name: "Catch22",
        group: 12,
        on: true,
    },
    Rule {
        name: "CauseItIsBecause",
        group: 10,
        on: true,
    },
    Rule {
        name: "CautionaryTale",
        group: 12,
        on: true,
    },
    Rule {
        name: "CeaseTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "Chalkboard",
        group: 2,
        on: true,
    },
    Rule {
        name: "ChampAtTheBit",
        group: 3,
        on: true,
    },
    Rule {
        name: "ChangeTack",
        group: 12,
        on: true,
    },
    Rule {
        name: "ChickenAndEgg",
        group: 12,
        on: true,
    },
    Rule {
        name: "ChineseCommunistParty",
        group: 0,
        on: true,
    },
    Rule {
        name: "ChockFull",
        group: 12,
        on: true,
    },
    Rule {
        name: "ClaimToFame",
        group: 3,
        on: true,
    },
    Rule {
        name: "ClicheAccent",
        group: 9,
        on: true,
    },
    Rule {
        name: "ClickThroughRate",
        group: 5,
        on: true,
    },
    Rule {
        name: "ClientOrServerSide",
        group: 3,
        on: true,
    },
    Rule {
        name: "CloseTightKnit",
        group: 9,
        on: true,
    },
    Rule {
        name: "CloudOnesJudgement",
        group: 3,
        on: true,
    },
    Rule {
        name: "CodeInWriteIn",
        group: 11,
        on: true,
    },
    Rule {
        name: "Codebase",
        group: 2,
        on: true,
    },
    Rule {
        name: "Codebases",
        group: 2,
        on: true,
    },
    Rule {
        name: "ColdModalTypo",
        group: 4,
        on: true,
    },
    Rule {
        name: "Combinate",
        group: 12,
        on: true,
    },
    Rule {
        name: "ComfortableWith",
        group: 12,
        on: true,
    },
    Rule {
        name: "CommaFixes",
        group: 5,
        on: true,
    },
    Rule {
        name: "CommitmentTo",
        group: 3,
        on: true,
    },
    Rule {
        name: "CompaniesProductsAndTrademarks",
        group: 0,
        on: true,
    },
    Rule {
        name: "CompeteWithEachOther",
        group: 12,
        on: true,
    },
    Rule {
        name: "ComplainAsNoun",
        group: 11,
        on: true,
    },
    Rule {
        name: "CompoundNouns",
        group: 8,
        on: true,
    },
    Rule {
        name: "CompoundSubjectI",
        group: 8,
        on: true,
    },
    Rule {
        name: "ComprisesOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "CompulseToCompel",
        group: 3,
        on: true,
    },
    Rule {
        name: "CondensateVerb",
        group: 12,
        on: true,
    },
    Rule {
        name: "CondenseAllThe",
        group: 10,
        on: true,
    },
    Rule {
        name: "Confident",
        group: 12,
        on: true,
    },
    Rule {
        name: "ConfirmThat",
        group: 3,
        on: true,
    },
    Rule {
        name: "ConstituteAs",
        group: 3,
        on: true,
    },
    Rule {
        name: "ConvenientStore",
        group: 12,
        on: true,
    },
    Rule {
        name: "CoolCalmCollected",
        group: 12,
        on: true,
    },
    Rule {
        name: "Copyright",
        group: 3,
        on: true,
    },
    Rule {
        name: "CorrectNumberSuffix",
        group: 6,
        on: true,
    },
    Rule {
        name: "Countries",
        group: 0,
        on: true,
    },
    Rule {
        name: "CoursingThroughVeins",
        group: 12,
        on: true,
    },
    Rule {
        name: "CraveFor",
        group: 12,
        on: true,
    },
    Rule {
        name: "CriteriaPhenomena",
        group: 14,
        on: true,
    },
    Rule {
        name: "CrossPlatform",
        group: 8,
        on: true,
    },
    Rule {
        name: "CureFor",
        group: 12,
        on: true,
    },
    Rule {
        name: "CuriousAbout",
        group: 11,
        on: true,
    },
    Rule {
        name: "CurrencyPlacement",
        group: 6,
        on: true,
    },
    Rule {
        name: "CuttingAgeEggcorn",
        group: 12,
        on: true,
    },
    Rule {
        name: "Cybersec",
        group: 10,
        on: true,
    },
    Rule {
        name: "Damages",
        group: 12,
        on: true,
    },
    Rule {
        name: "DampSquib",
        group: 12,
        on: true,
    },
    Rule {
        name: "Dashes",
        group: 5,
        on: true,
    },
    Rule {
        name: "DateBackFrom",
        group: 3,
        on: true,
    },
    Rule {
        name: "DayAndAge",
        group: 6,
        on: true,
    },
    Rule {
        name: "DayOneNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "Deadlift",
        group: 2,
        on: true,
    },
    Rule {
        name: "DefiniteArticle",
        group: 3,
        on: true,
    },
    Rule {
        name: "DegreesKelvin",
        group: 6,
        on: true,
    },
    Rule {
        name: "DegreesKelvinSymbol",
        group: 6,
        on: true,
    },
    Rule {
        name: "DenyOffer",
        group: 12,
        on: true,
    },
    Rule {
        name: "DependOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "Dereference",
        group: 9,
        on: true,
    },
    Rule {
        name: "Desktop",
        group: 2,
        on: true,
    },
    Rule {
        name: "DespiteItIs",
        group: 14,
        on: true,
    },
    Rule {
        name: "DespiteOf",
        group: 14,
        on: true,
    },
    Rule {
        name: "Devops",
        group: 2,
        on: true,
    },
    Rule {
        name: "DidPast",
        group: 14,
        on: true,
    },
    Rule {
        name: "Didnt",
        group: 14,
        on: true,
    },
    Rule {
        name: "DigUnderTheHood",
        group: 12,
        on: true,
    },
    Rule {
        name: "DigestiveTract",
        group: 3,
        on: true,
    },
    Rule {
        name: "DiscourseMarkers",
        group: 10,
        on: true,
    },
    Rule {
        name: "Discuss",
        group: 3,
        on: true,
    },
    Rule {
        name: "DisjointPrefixes",
        group: 14,
        on: true,
    },
    Rule {
        name: "DissembleDisassemble",
        group: 12,
        on: true,
    },
    Rule {
        name: "DoIAdjective",
        group: 11,
        on: true,
    },
    Rule {
        name: "DoMistake",
        group: 12,
        on: true,
    },
    Rule {
        name: "DoNotWant",
        group: 9,
        on: true,
    },
    Rule {
        name: "DoToDueTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "DoesOrDose",
        group: 3,
        on: true,
    },
    Rule {
        name: "DoinToDoing",
        group: 9,
        on: true,
    },
    Rule {
        name: "DontCan",
        group: 11,
        on: true,
    },
    Rule {
        name: "DotInitialisms",
        group: 5,
        on: true,
    },
    Rule {
        name: "DoubleCheckHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "DoubleClick",
        group: 8,
        on: true,
    },
    Rule {
        name: "DoubleEdgedSword",
        group: 3,
        on: true,
    },
    Rule {
        name: "DoubleModal",
        group: 11,
        on: true,
    },
    Rule {
        name: "DoubleNegative",
        group: 11,
        on: true,
    },
    Rule {
        name: "DoublePossessiveNounPhrase",
        group: 10,
        on: true,
    },
    Rule {
        name: "DueDiligence",
        group: 12,
        on: true,
    },
    Rule {
        name: "DuringAges",
        group: 12,
        on: true,
    },
    Rule {
        name: "EachAndEveryOne",
        group: 11,
        on: true,
    },
    Rule {
        name: "EachOthersPossessive",
        group: 7,
        on: true,
    },
    Rule {
        name: "EagleEyed",
        group: 5,
        on: true,
    },
    Rule {
        name: "EasyGoingCompoundAdjective",
        group: 8,
        on: true,
    },
    Rule {
        name: "EggYolk",
        group: 12,
        on: true,
    },
    Rule {
        name: "EllipsisLength",
        group: 5,
        on: true,
    },
    Rule {
        name: "ElsePossessive",
        group: 7,
        on: true,
    },
    Rule {
        name: "EludedTo",
        group: 9,
        on: true,
    },
    Rule {
        name: "EnMasse",
        group: 12,
        on: true,
    },
    Rule {
        name: "EnRoute",
        group: 12,
        on: true,
    },
    Rule {
        name: "EnvironmentVariable",
        group: 3,
        on: true,
    },
    Rule {
        name: "EverEvery",
        group: 12,
        on: true,
    },
    Rule {
        name: "EverPresent",
        group: 5,
        on: true,
    },
    Rule {
        name: "EverPronounRelPronoun",
        group: 10,
        on: true,
    },
    Rule {
        name: "EverSince",
        group: 9,
        on: true,
    },
    Rule {
        name: "EveryOnceAndAgain",
        group: 12,
        on: true,
    },
    Rule {
        name: "EverySingleOneOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "EveryTime",
        group: 6,
        on: true,
    },
    Rule {
        name: "Everybody",
        group: 2,
        on: true,
    },
    Rule {
        name: "Everyday",
        group: 12,
        on: true,
    },
    Rule {
        name: "Everyone",
        group: 2,
        on: true,
    },
    Rule {
        name: "Everywhere",
        group: 2,
        on: true,
    },
    Rule {
        name: "ExMachina",
        group: 9,
        on: true,
    },
    Rule {
        name: "Excellent",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExceptOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "ExitedExcitedContext",
        group: 9,
        on: true,
    },
    Rule {
        name: "ExpandAlgorithm",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandAlloc",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandArgument",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandBecause",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandConfiguration",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandControl",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandCoordinate",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandDecl",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandDependencies",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandDereference",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandDirectory",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandFavourite",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandForward",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandGovt",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandLegitimate",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandMemoryShorthands",
        group: 6,
        on: true,
    },
    Rule {
        name: "ExpandMinimum",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandNotification",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandParameter",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandPeople",
        group: 6,
        on: true,
    },
    Rule {
        name: "ExpandPerformance",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandPointer",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandPreference",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandPrevious",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandStandardInputAndOutput",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandThough",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandThrough",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandTimeShorthands",
        group: 6,
        on: true,
    },
    Rule {
        name: "ExpandVulnerability",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExpandWith",
        group: 10,
        on: true,
    },
    Rule {
        name: "ExpandWithout",
        group: 10,
        on: true,
    },
    Rule {
        name: "Expat",
        group: 3,
        on: true,
    },
    Rule {
        name: "Expatriate",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExplainLikeImFive",
        group: 1,
        on: true,
    },
    Rule {
        name: "ExplanationMark",
        group: 3,
        on: true,
    },
    Rule {
        name: "ExtendOrExtent",
        group: 3,
        on: true,
    },
    Rule {
        name: "FaceFirst",
        group: 5,
        on: true,
    },
    Rule {
        name: "FairBit",
        group: 12,
        on: true,
    },
    Rule {
        name: "FallBelow",
        group: 12,
        on: true,
    },
    Rule {
        name: "Fanfare",
        group: 2,
        on: true,
    },
    Rule {
        name: "FarAndFewBetween",
        group: 12,
        on: true,
    },
    Rule {
        name: "FarBeIt",
        group: 12,
        on: true,
    },
    Rule {
        name: "FascinatedBy",
        group: 12,
        on: true,
    },
    Rule {
        name: "FastPaste",
        group: 12,
        on: true,
    },
    Rule {
        name: "FatalOutcome",
        group: 10,
        on: true,
    },
    Rule {
        name: "FedUpWith",
        group: 14,
        on: true,
    },
    Rule {
        name: "FeelFell",
        group: 12,
        on: true,
    },
    Rule {
        name: "FellowCoRedundancy",
        group: 10,
        on: true,
    },
    Rule {
        name: "FetalPosition",
        group: 9,
        on: true,
    },
    Rule {
        name: "FewUnitsOfTimeAgo",
        group: 6,
        on: true,
    },
    Rule {
        name: "FibreOptic",
        group: 12,
        on: true,
    },
    Rule {
        name: "FillerWords",
        group: 10,
        on: true,
    },
    Rule {
        name: "FindFine",
        group: 14,
        on: true,
    },
    Rule {
        name: "FindOut",
        group: 14,
        on: true,
    },
    Rule {
        name: "FinishingTouches",
        group: 12,
        on: true,
    },
    Rule {
        name: "FirstAidKit",
        group: 12,
        on: true,
    },
    Rule {
        name: "FirstPersonModifierHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "FishNorFowl",
        group: 12,
        on: true,
    },
    Rule {
        name: "FlauntForFlout",
        group: 3,
        on: true,
    },
    Rule {
        name: "FleshOutVsFullFledged",
        group: 12,
        on: true,
    },
    Rule {
        name: "FoamAtTheMouth",
        group: 3,
        on: true,
    },
    Rule {
        name: "FondOn",
        group: 14,
        on: true,
    },
    Rule {
        name: "FootInchMinuteSecondSymbols",
        group: 6,
        on: true,
    },
    Rule {
        name: "FootTheBill",
        group: 3,
        on: true,
    },
    Rule {
        name: "ForALongTime",
        group: 6,
        on: true,
    },
    Rule {
        name: "ForAWhile",
        group: 9,
        on: true,
    },
    Rule {
        name: "ForArgumentsSake",
        group: 12,
        on: true,
    },
    Rule {
        name: "ForFreeOfCharge",
        group: 10,
        on: true,
    },
    Rule {
        name: "ForNoun",
        group: 11,
        on: true,
    },
    Rule {
        name: "ForSameReason",
        group: 11,
        on: true,
    },
    Rule {
        name: "ForTheMostPart",
        group: 12,
        on: true,
    },
    Rule {
        name: "ForTheNthTime",
        group: 12,
        on: true,
    },
    Rule {
        name: "ForWhatItsWorth",
        group: 1,
        on: true,
    },
    Rule {
        name: "ForYourInformation",
        group: 1,
        on: true,
    },
    Rule {
        name: "FormativeYears",
        group: 3,
        on: true,
    },
    Rule {
        name: "FreePredicate",
        group: 12,
        on: true,
    },
    Rule {
        name: "FreeRein",
        group: 12,
        on: true,
    },
    Rule {
        name: "Freezing",
        group: 10,
        on: true,
    },
    Rule {
        name: "FriendOfMe",
        group: 12,
        on: true,
    },
    Rule {
        name: "FromTheGetGo",
        group: 5,
        on: true,
    },
    Rule {
        name: "FullToTheBrim",
        group: 11,
        on: true,
    },
    Rule {
        name: "Furthermore",
        group: 2,
        on: true,
    },
    Rule {
        name: "FuzzyLogic",
        group: 12,
        on: true,
    },
    Rule {
        name: "GetAccessAt",
        group: 14,
        on: true,
    },
    Rule {
        name: "GetPassGoPass",
        group: 11,
        on: true,
    },
    Rule {
        name: "GetRidOf",
        group: 3,
        on: true,
    },
    Rule {
        name: "GetUsedTo",
        group: 3,
        on: true,
    },
    Rule {
        name: "GildedAge",
        group: 12,
        on: true,
    },
    Rule {
        name: "GoMissing",
        group: 12,
        on: true,
    },
    Rule {
        name: "GoSoFarAsTo",
        group: 14,
        on: true,
    },
    Rule {
        name: "GoToSleep",
        group: 12,
        on: true,
    },
    Rule {
        name: "GoToWar",
        group: 14,
        on: true,
    },
    Rule {
        name: "GoggleBrand",
        group: 4,
        on: true,
    },
    Rule {
        name: "GoingTo",
        group: 9,
        on: true,
    },
    Rule {
        name: "Gonna",
        group: 10,
        on: true,
    },
    Rule {
        name: "GoodAt",
        group: 12,
        on: true,
    },
    Rule {
        name: "GoogleNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "Gotta",
        group: 10,
        on: true,
    },
    Rule {
        name: "GrindToAHalt",
        group: 3,
        on: true,
    },
    Rule {
        name: "Guesswork",
        group: 2,
        on: true,
    },
    Rule {
        name: "GuineaBissau",
        group: 5,
        on: true,
    },
    Rule {
        name: "HadOf",
        group: 11,
        on: true,
    },
    Rule {
        name: "HalfAnHour",
        group: 6,
        on: true,
    },
    Rule {
        name: "Hallucination",
        group: 9,
        on: true,
    },
    Rule {
        name: "Handful",
        group: 12,
        on: true,
    },
    Rule {
        name: "HandfulOfMore",
        group: 3,
        on: true,
    },
    Rule {
        name: "Haphazard",
        group: 12,
        on: true,
    },
    Rule {
        name: "HaveAHardTime",
        group: 12,
        on: true,
    },
    Rule {
        name: "HaveNegNoAny",
        group: 11,
        on: true,
    },
    Rule {
        name: "HavePassed",
        group: 3,
        on: true,
    },
    Rule {
        name: "HavePronoun",
        group: 7,
        on: true,
    },
    Rule {
        name: "HaveTakeALook",
        group: 14,
        on: true,
    },
    Rule {
        name: "Hazzle",
        group: 9,
        on: true,
    },
    Rule {
        name: "HeDos",
        group: 7,
        on: true,
    },
    Rule {
        name: "HeartToHeard",
        group: 7,
        on: true,
    },
    Rule {
        name: "Hedging",
        group: 10,
        on: true,
    },
    Rule {
        name: "HelloGreeting",
        group: 12,
        on: true,
    },
    Rule {
        name: "HelpedPast",
        group: 11,
        on: true,
    },
    Rule {
        name: "Henceforth",
        group: 2,
        on: true,
    },
    Rule {
        name: "Hereby",
        group: 12,
        on: true,
    },
    Rule {
        name: "HiddenIn",
        group: 12,
        on: true,
    },
    Rule {
        name: "HighLowStandards",
        group: 12,
        on: true,
    },
    Rule {
        name: "Hijack",
        group: 3,
        on: true,
    },
    Rule {
        name: "HitTheNailOnTheHead",
        group: 3,
        on: true,
    },
    Rule {
        name: "Holidays",
        group: 0,
        on: true,
    },
    Rule {
        name: "HolyWar",
        group: 3,
        on: true,
    },
    Rule {
        name: "HomeInOn",
        group: 3,
        on: true,
    },
    Rule {
        name: "HopHope",
        group: 12,
        on: true,
    },
    Rule {
        name: "HowDoesCompared",
        group: 12,
        on: true,
    },
    Rule {
        name: "HowItLooksLike",
        group: 3,
        on: true,
    },
    Rule {
        name: "HowMach",
        group: 9,
        on: true,
    },
    Rule {
        name: "HowTo",
        group: 11,
        on: true,
    },
    Rule {
        name: "However",
        group: 2,
        on: true,
    },
    Rule {
        name: "HumanBeings",
        group: 11,
        on: true,
    },
    Rule {
        name: "HumanLife",
        group: 9,
        on: true,
    },
    Rule {
        name: "HungerPang",
        group: 12,
        on: true,
    },
    Rule {
        name: "HyphenateNumberDay",
        group: 6,
        on: true,
    },
    Rule {
        name: "IAm",
        group: 7,
        on: true,
    },
    Rule {
        name: "IAmAgreement",
        group: 7,
        on: true,
    },
    Rule {
        name: "IDo",
        group: 7,
        on: true,
    },
    Rule {
        name: "IDontKnow",
        group: 1,
        on: true,
    },
    Rule {
        name: "IfIRecallCorrectly",
        group: 1,
        on: true,
    },
    Rule {
        name: "IfIUnderstandCorrectly",
        group: 1,
        on: true,
    },
    Rule {
        name: "IfWouldve",
        group: 11,
        on: true,
    },
    Rule {
        name: "IfYouKnowYouKnow",
        group: 1,
        on: true,
    },
    Rule {
        name: "ImitateFrom",
        group: 12,
        on: true,
    },
    Rule {
        name: "ImplementIn",
        group: 12,
        on: true,
    },
    Rule {
        name: "Impressed",
        group: 12,
        on: true,
    },
    Rule {
        name: "InADifferentDirection",
        group: 12,
        on: true,
    },
    Rule {
        name: "InAHurry",
        group: 12,
        on: true,
    },
    Rule {
        name: "InAWhile",
        group: 11,
        on: true,
    },
    Rule {
        name: "InAnIdealWorld",
        group: 12,
        on: true,
    },
    Rule {
        name: "InAnyWay",
        group: 11,
        on: true,
    },
    Rule {
        name: "InCaseYouMissedIt",
        group: 1,
        on: true,
    },
    Rule {
        name: "InDemandInDepth",
        group: 5,
        on: true,
    },
    Rule {
        name: "InDetail",
        group: 3,
        on: true,
    },
    Rule {
        name: "InDueCourse",
        group: 12,
        on: true,
    },
    Rule {
        name: "InFavourOfDoing",
        group: 12,
        on: true,
    },
    Rule {
        name: "InHindsight",
        group: 12,
        on: true,
    },
    Rule {
        name: "InLieuOf",
        group: 9,
        on: true,
    },
    Rule {
        name: "InMyHumbleOpinion",
        group: 1,
        on: true,
    },
    Rule {
        name: "InMyOpinion",
        group: 1,
        on: true,
    },
    Rule {
        name: "InNeedOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "InOfItself",
        group: 7,
        on: true,
    },
    Rule {
        name: "InOnTheCards",
        group: 14,
        on: true,
    },
    Rule {
        name: "InOnesDefense",
        group: 12,
        on: true,
    },
    Rule {
        name: "InRealLife",
        group: 1,
        on: true,
    },
    Rule {
        name: "InRetaliationTo",
        group: 11,
        on: true,
    },
    Rule {
        name: "InStock",
        group: 12,
        on: true,
    },
    Rule {
        name: "InThe",
        group: 9,
        on: true,
    },
    Rule {
        name: "InTheFirstPlace",
        group: 12,
        on: true,
    },
    Rule {
        name: "InTheGrandSchemeOfThings",
        group: 12,
        on: true,
    },
    Rule {
        name: "InTheMoodFor",
        group: 11,
        on: true,
    },
    Rule {
        name: "InTheSameVein",
        group: 12,
        on: true,
    },
    Rule {
        name: "InThisThatRegard",
        group: 12,
        on: true,
    },
    Rule {
        name: "InTimeFromNow",
        group: 6,
        on: true,
    },
    Rule {
        name: "IncidentReport",
        group: 12,
        on: true,
    },
    Rule {
        name: "IncludingButNotLimitedToPunctuation",
        group: 5,
        on: true,
    },
    Rule {
        name: "InflectedVerbAfterTo",
        group: 11,
        on: true,
    },
    Rule {
        name: "InflectionPoint",
        group: 3,
        on: true,
    },
    Rule {
        name: "Initiatively",
        group: 12,
        on: true,
    },
    Rule {
        name: "Insensitive",
        group: 12,
        on: true,
    },
    Rule {
        name: "Insofar",
        group: 2,
        on: true,
    },
    Rule {
        name: "InspiredBy",
        group: 12,
        on: true,
    },
    Rule {
        name: "Instead",
        group: 2,
        on: true,
    },
    Rule {
        name: "InsteadOf",
        group: 11,
        on: true,
    },
    Rule {
        name: "Insurmountable",
        group: 12,
        on: true,
    },
    Rule {
        name: "Intact",
        group: 2,
        on: true,
    },
    Rule {
        name: "InterestedIn",
        group: 12,
        on: true,
    },
    Rule {
        name: "IntroCueCommaBeforeThanks",
        group: 5,
        on: true,
    },
    Rule {
        name: "InvestIn",
        group: 3,
        on: true,
    },
    Rule {
        name: "IsBeenAuxSequence",
        group: 11,
        on: true,
    },
    Rule {
        name: "IsKnownFor",
        group: 9,
        on: true,
    },
    Rule {
        name: "ItAreTheOne",
        group: 11,
        on: true,
    },
    Rule {
        name: "ItCan",
        group: 9,
        on: true,
    },
    Rule {
        name: "ItLooksLikeThat",
        group: 12,
        on: true,
    },
    Rule {
        name: "ItTimeAuxiliary",
        group: 6,
        on: true,
    },
    Rule {
        name: "ItsContraction",
        group: 7,
        on: true,
    },
    Rule {
        name: "ItsPossessive",
        group: 7,
        on: true,
    },
    Rule {
        name: "Itself",
        group: 2,
        on: true,
    },
    Rule {
        name: "IveGotTo",
        group: 9,
        on: true,
    },
    Rule {
        name: "JawDropping",
        group: 12,
        on: true,
    },
    Rule {
        name: "JealousOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "JetpackNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "JohnsHopkins",
        group: 4,
        on: true,
    },
    Rule {
        name: "JumpTheGun",
        group: 12,
        on: true,
    },
    Rule {
        name: "JustDeserts",
        group: 9,
        on: true,
    },
    Rule {
        name: "Keystroke",
        group: 2,
        on: true,
    },
    Rule {
        name: "Keystrokes",
        group: 2,
        on: true,
    },
    Rule {
        name: "KidFriendly",
        group: 12,
        on: true,
    },
    Rule {
        name: "KindOf",
        group: 10,
        on: true,
    },
    Rule {
        name: "KindRegards",
        group: 9,
        on: true,
    },
    Rule {
        name: "KindSortOf",
        group: 9,
        on: true,
    },
    Rule {
        name: "KnowNothingVerb",
        group: 11,
        on: true,
    },
    Rule {
        name: "Koreas",
        group: 0,
        on: true,
    },
    Rule {
        name: "Laos",
        group: 0,
        on: true,
    },
    Rule {
        name: "Laptop",
        group: 2,
        on: true,
    },
    Rule {
        name: "LastButNotLeast",
        group: 12,
        on: true,
    },
    Rule {
        name: "LastDitch",
        group: 8,
        on: true,
    },
    Rule {
        name: "LastNight",
        group: 12,
        on: true,
    },
    Rule {
        name: "LaughOfAt",
        group: 12,
        on: true,
    },
    Rule {
        name: "LayoutVerb",
        group: 3,
        on: true,
    },
    Rule {
        name: "LeadRiseTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "LeaveToFor",
        group: 12,
        on: true,
    },
    Rule {
        name: "LeavingInDroves",
        group: 12,
        on: true,
    },
    Rule {
        name: "LeftRightHand",
        group: 12,
        on: true,
    },
    Rule {
        name: "LessWorse",
        group: 12,
        on: true,
    },
    Rule {
        name: "LetAlone",
        group: 9,
        on: true,
    },
    Rule {
        name: "LetMeKnow",
        group: 1,
        on: true,
    },
    Rule {
        name: "LetToDo",
        group: 11,
        on: true,
    },
    Rule {
        name: "LetsConfusion",
        group: 14,
        on: true,
    },
    Rule {
        name: "LevelOfDetails",
        group: 11,
        on: true,
    },
    Rule {
        name: "Lifetime",
        group: 2,
        on: true,
    },
    Rule {
        name: "LikeAsIf",
        group: 11,
        on: true,
    },
    Rule {
        name: "LikeThePlague",
        group: 12,
        on: true,
    },
    Rule {
        name: "LikeTheresNoTomorrow",
        group: 12,
        on: true,
    },
    Rule {
        name: "LikelyHood",
        group: 12,
        on: true,
    },
    Rule {
        name: "Likewise",
        group: 12,
        on: true,
    },
    Rule {
        name: "LinesOfCode",
        group: 6,
        on: true,
    },
    Rule {
        name: "LinkedList",
        group: 12,
        on: true,
    },
    Rule {
        name: "LitotesDirectPositive",
        group: 3,
        on: true,
    },
    Rule {
        name: "LittleKnown",
        group: 12,
        on: true,
    },
    Rule {
        name: "LongSentences",
        group: 10,
        on: true,
    },
    Rule {
        name: "LongTimeAgo",
        group: 12,
        on: true,
    },
    Rule {
        name: "LookDownOnesNose",
        group: 12,
        on: true,
    },
    Rule {
        name: "LookForwardTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "LookInto",
        group: 11,
        on: true,
    },
    Rule {
        name: "Lookalike",
        group: 9,
        on: true,
    },
    Rule {
        name: "LookingForwardTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "LooksLikes",
        group: 9,
        on: true,
    },
    Rule {
        name: "Lots",
        group: 12,
        on: true,
    },
    Rule {
        name: "LowHangingFruit",
        group: 12,
        on: true,
    },
    Rule {
        name: "MakeDoWith",
        group: 3,
        on: true,
    },
    Rule {
        name: "MakeItSeem",
        group: 3,
        on: true,
    },
    Rule {
        name: "MakeSense",
        group: 3,
        on: true,
    },
    Rule {
        name: "MakeupCompoundNoun",
        group: 8,
        on: true,
    },
    Rule {
        name: "Malaysia",
        group: 0,
        on: true,
    },
    Rule {
        name: "ManagerialReins",
        group: 12,
        on: true,
    },
    Rule {
        name: "MassExodus",
        group: 12,
        on: true,
    },
    Rule {
        name: "MassNouns",
        group: 11,
        on: true,
    },
    Rule {
        name: "MayOfPronoun",
        group: 9,
        on: true,
    },
    Rule {
        name: "MeansALotTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "Meanwhile",
        group: 2,
        on: true,
    },
    Rule {
        name: "MercedesBenzHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "MergeWords",
        group: 8,
        on: true,
    },
    Rule {
        name: "MetaNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "MicrosoftNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "Middleware",
        group: 2,
        on: true,
    },
    Rule {
        name: "MissingDeterminer",
        group: 11,
        on: true,
    },
    Rule {
        name: "MissingPreposition",
        group: 11,
        on: true,
    },
    Rule {
        name: "MissingTo",
        group: 11,
        on: true,
    },
    Rule {
        name: "Misspell",
        group: 9,
        on: true,
    },
    Rule {
        name: "Misunderstand",
        group: 2,
        on: true,
    },
    Rule {
        name: "Misunderstood",
        group: 2,
        on: true,
    },
    Rule {
        name: "Misuse",
        group: 2,
        on: true,
    },
    Rule {
        name: "Misused",
        group: 2,
        on: true,
    },
    Rule {
        name: "MixedBag",
        group: 12,
        on: true,
    },
    Rule {
        name: "ModalBeAdjective",
        group: 11,
        on: true,
    },
    Rule {
        name: "ModalOf",
        group: 11,
        on: true,
    },
    Rule {
        name: "ModalSeem",
        group: 11,
        on: true,
    },
    Rule {
        name: "Months",
        group: 6,
        on: true,
    },
    Rule {
        name: "Monumentous",
        group: 12,
        on: true,
    },
    Rule {
        name: "MootPoint",
        group: 3,
        on: true,
    },
    Rule {
        name: "MoreAdjective",
        group: 11,
        on: false,
    },
    Rule {
        name: "MoreBetter",
        group: 10,
        on: true,
    },
    Rule {
        name: "MoreThanMeetsTheEye",
        group: 12,
        on: true,
    },
    Rule {
        name: "MoreThatLikely",
        group: 9,
        on: true,
    },
    Rule {
        name: "MostNumber",
        group: 6,
        on: true,
    },
    Rule {
        name: "MostOfTheTimes",
        group: 6,
        on: true,
    },
    Rule {
        name: "Multicore",
        group: 2,
        on: true,
    },
    Rule {
        name: "Multimedia",
        group: 2,
        on: true,
    },
    Rule {
        name: "MultipleFrequencyAdverbs",
        group: 10,
        on: true,
    },
    Rule {
        name: "MultipleSequentialPronouns",
        group: 7,
        on: true,
    },
    Rule {
        name: "Multithreading",
        group: 2,
        on: true,
    },
    Rule {
        name: "MyHouse",
        group: 7,
        on: true,
    },
    Rule {
        name: "Myself",
        group: 2,
        on: true,
    },
    Rule {
        name: "NailInCoffin",
        group: 12,
        on: true,
    },
    Rule {
        name: "NailOnTheHead",
        group: 14,
        on: true,
    },
    Rule {
        name: "NakedEye",
        group: 11,
        on: true,
    },
    Rule {
        name: "NationalCapitals",
        group: 0,
        on: true,
    },
    Rule {
        name: "NeedHelp",
        group: 7,
        on: true,
    },
    Rule {
        name: "NeedToNoun",
        group: 11,
        on: true,
    },
    Rule {
        name: "NeitherHereNorThere",
        group: 12,
        on: true,
    },
    Rule {
        name: "NerveRacking",
        group: 12,
        on: true,
    },
    Rule {
        name: "NervousWreck",
        group: 3,
        on: true,
    },
    Rule {
        name: "NeverMind",
        group: 1,
        on: true,
    },
    Rule {
        name: "NoFrenchSpaces",
        group: 5,
        on: true,
    },
    Rule {
        name: "NoHarmNoFoul",
        group: 12,
        on: true,
    },
    Rule {
        name: "NoLonger",
        group: 12,
        on: true,
    },
    Rule {
        name: "NoLongerPronoun",
        group: 12,
        on: true,
    },
    Rule {
        name: "NoMatchFor",
        group: 12,
        on: true,
    },
    Rule {
        name: "NoOxfordComma",
        group: 5,
        on: false,
    },
    Rule {
        name: "NobelNoble",
        group: 9,
        on: true,
    },
    Rule {
        name: "Nobody",
        group: 12,
        on: true,
    },
    Rule {
        name: "NominalWants",
        group: 11,
        on: true,
    },
    Rule {
        name: "Nonetheless",
        group: 2,
        on: true,
    },
    Rule {
        name: "NorModalPronoun",
        group: 7,
        on: true,
    },
    Rule {
        name: "NotBeAfterNot",
        group: 11,
        on: true,
    },
    Rule {
        name: "NotForLackOf",
        group: 3,
        on: true,
    },
    Rule {
        name: "NotIn",
        group: 9,
        on: true,
    },
    Rule {
        name: "NotLongAfter",
        group: 9,
        on: true,
    },
    Rule {
        name: "NotOnly",
        group: 3,
        on: true,
    },
    Rule {
        name: "NotOnlyInversion",
        group: 14,
        on: true,
    },
    Rule {
        name: "NotTo",
        group: 9,
        on: true,
    },
    Rule {
        name: "NotablePlaces",
        group: 0,
        on: true,
    },
    Rule {
        name: "Nothing",
        group: 2,
        on: true,
    },
    Rule {
        name: "Notwithstanding",
        group: 2,
        on: true,
    },
    Rule {
        name: "NounVerbConfusion",
        group: 11,
        on: true,
    },
    Rule {
        name: "NowKnownAs",
        group: 12,
        on: true,
    },
    Rule {
        name: "NowWay",
        group: 9,
        on: true,
    },
    Rule {
        name: "Nowadays",
        group: 3,
        on: true,
    },
    Rule {
        name: "Nowhere",
        group: 2,
        on: true,
    },
    Rule {
        name: "NumberSuffixCapitalization",
        group: 4,
        on: true,
    },
    Rule {
        name: "NumericRangeEnDash",
        group: 12,
        on: true,
    },
    Rule {
        name: "ObsessPreposition",
        group: 11,
        on: true,
    },
    Rule {
        name: "OceansAndSeas",
        group: 0,
        on: true,
    },
    Rule {
        name: "OfCourse",
        group: 12,
        on: true,
    },
    Rule {
        name: "OfOff",
        group: 12,
        on: true,
    },
    Rule {
        name: "OffLimits",
        group: 12,
        on: true,
    },
    Rule {
        name: "OffTheCuff",
        group: 5,
        on: true,
    },
    Rule {
        name: "Oftentimes",
        group: 2,
        on: true,
    },
    Rule {
        name: "OhMyGod",
        group: 1,
        on: true,
    },
    Rule {
        name: "OkToOkay",
        group: 9,
        on: true,
    },
    Rule {
        name: "OldWivesTale",
        group: 12,
        on: true,
    },
    Rule {
        name: "OldestInTheBook",
        group: 12,
        on: true,
    },
    Rule {
        name: "OnADailyBasis",
        group: 12,
        on: true,
    },
    Rule {
        name: "OnFirstGlance",
        group: 12,
        on: true,
    },
    Rule {
        name: "OnFloor",
        group: 12,
        on: true,
    },
    Rule {
        name: "OnSecondThought",
        group: 6,
        on: true,
    },
    Rule {
        name: "OnTheFence",
        group: 12,
        on: true,
    },
    Rule {
        name: "OnTheOtherHand",
        group: 1,
        on: true,
    },
    Rule {
        name: "OnTheSpurOfTheMoment",
        group: 12,
        on: true,
    },
    Rule {
        name: "OnTopOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "OnceInAWhile",
        group: 12,
        on: true,
    },
    Rule {
        name: "OnceOrTwice",
        group: 12,
        on: true,
    },
    Rule {
        name: "OneAndTheSame",
        group: 11,
        on: true,
    },
    Rule {
        name: "OneFellSwoop",
        group: 12,
        on: true,
    },
    Rule {
        name: "OneHanded",
        group: 5,
        on: true,
    },
    Rule {
        name: "OneOfTheSingular",
        group: 11,
        on: true,
    },
    Rule {
        name: "OnesOwnAccord",
        group: 11,
        on: true,
    },
    Rule {
        name: "OnesSelf",
        group: 12,
        on: true,
    },
    Rule {
        name: "OpenCompounds",
        group: 8,
        on: true,
    },
    Rule {
        name: "OpenTheLight",
        group: 8,
        on: true,
    },
    Rule {
        name: "OperatingSystem",
        group: 3,
        on: true,
    },
    Rule {
        name: "OrthographicConsistency",
        group: 9,
        on: true,
    },
    Rule {
        name: "OughtToBe",
        group: 11,
        on: true,
    },
    Rule {
        name: "OutOfCuriosity",
        group: 12,
        on: true,
    },
    Rule {
        name: "OutOfDate",
        group: 12,
        on: true,
    },
    Rule {
        name: "OutOfOutsideTheBox",
        group: 12,
        on: true,
    },
    Rule {
        name: "OutOfSync",
        group: 9,
        on: true,
    },
    Rule {
        name: "OutOfTheBox",
        group: 1,
        on: true,
    },
    Rule {
        name: "OutOfTheWindow",
        group: 13,
        on: true,
    },
    Rule {
        name: "OverPlus",
        group: 10,
        on: true,
    },
    Rule {
        name: "Overall",
        group: 2,
        on: true,
    },
    Rule {
        name: "Overclocking",
        group: 2,
        on: true,
    },
    Rule {
        name: "Overload",
        group: 2,
        on: true,
    },
    Rule {
        name: "Overnight",
        group: 2,
        on: true,
    },
    Rule {
        name: "OvertimeCompoundNoun",
        group: 8,
        on: true,
    },
    Rule {
        name: "OxfordComma",
        group: 5,
        on: true,
    },
    Rule {
        name: "Oxymorons",
        group: 12,
        on: true,
    },
    Rule {
        name: "PaleByComparison",
        group: 12,
        on: true,
    },
    Rule {
        name: "PartsOfSpeech",
        group: 11,
        on: true,
    },
    Rule {
        name: "PassedPast",
        group: 12,
        on: true,
    },
    Rule {
        name: "PassersBy",
        group: 3,
        on: true,
    },
    Rule {
        name: "PassionateAbout",
        group: 12,
        on: true,
    },
    Rule {
        name: "PasswordProtectedHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "PayForPrice",
        group: 12,
        on: true,
    },
    Rule {
        name: "Payed",
        group: 3,
        on: true,
    },
    Rule {
        name: "PeaceOfMind",
        group: 12,
        on: true,
    },
    Rule {
        name: "PedalToTheMetal",
        group: 9,
        on: true,
    },
    Rule {
        name: "PeekBehindTheCurtain",
        group: 3,
        on: true,
    },
    Rule {
        name: "PerSe",
        group: 9,
        on: true,
    },
    Rule {
        name: "PhrasalVerbAsCompoundNoun",
        group: 8,
        on: true,
    },
    Rule {
        name: "Piggyback",
        group: 3,
        on: true,
    },
    Rule {
        name: "PiqueInterest",
        group: 12,
        on: true,
    },
    Rule {
        name: "PlayAFactor",
        group: 12,
        on: true,
    },
    Rule {
        name: "PleasRequestVerb",
        group: 9,
        on: true,
    },
    Rule {
        name: "PleaseTakeALook",
        group: 1,
        on: true,
    },
    Rule {
        name: "PluralDecades",
        group: 6,
        on: true,
    },
    Rule {
        name: "PluralWrongWordOfPhrase",
        group: 11,
        on: true,
    },
    Rule {
        name: "PocketCastsNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "PointsOfView",
        group: 11,
        on: true,
    },
    Rule {
        name: "PortAuPrince",
        group: 5,
        on: true,
    },
    Rule {
        name: "PortoNovo",
        group: 5,
        on: true,
    },
    Rule {
        name: "PossessiveNoun",
        group: 7,
        on: false,
    },
    Rule {
        name: "PossessiveYour",
        group: 7,
        on: true,
    },
    Rule {
        name: "PostItNoteHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "Postpone",
        group: 2,
        on: true,
    },
    Rule {
        name: "PrayingMantis",
        group: 12,
        on: true,
    },
    Rule {
        name: "PreferPleaded",
        group: 12,
        on: true,
    },
    Rule {
        name: "PreferPled",
        group: 12,
        on: false,
    },
    Rule {
        name: "PreferSneaked",
        group: 12,
        on: true,
    },
    Rule {
        name: "PreferSnuck",
        group: 12,
        on: false,
    },
    Rule {
        name: "PreferenceAsVerb",
        group: 12,
        on: true,
    },
    Rule {
        name: "PrincipleToPrincipalRoleNoun",
        group: 11,
        on: true,
    },
    Rule {
        name: "ProgressiveNeedsBe",
        group: 11,
        on: true,
    },
    Rule {
        name: "PronounAre",
        group: 7,
        on: true,
    },
    Rule {
        name: "PronounContraction",
        group: 7,
        on: true,
    },
    Rule {
        name: "PronounInflectionBe",
        group: 7,
        on: true,
    },
    Rule {
        name: "PronounKnew",
        group: 7,
        on: true,
    },
    Rule {
        name: "PronounVerbAgreement",
        group: 7,
        on: true,
    },
    Rule {
        name: "Proofread",
        group: 2,
        on: true,
    },
    Rule {
        name: "ProperNouns",
        group: 0,
        on: true,
    },
    Rule {
        name: "Provocate",
        group: 3,
        on: true,
    },
    Rule {
        name: "QuantifierNeedsOf",
        group: 11,
        on: true,
    },
    Rule {
        name: "QuantifierNumeralConflict",
        group: 11,
        on: true,
    },
    Rule {
        name: "QuestionVerbAgreement",
        group: 11,
        on: true,
    },
    Rule {
        name: "QuiteMany",
        group: 12,
        on: true,
    },
    Rule {
        name: "QuiteQuiet",
        group: 10,
        on: true,
    },
    Rule {
        name: "QuoteSpacing",
        group: 5,
        on: true,
    },
    Rule {
        name: "RackOnesBrain",
        group: 12,
        on: true,
    },
    Rule {
        name: "RainbowColoredHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "RallyToReally",
        group: 9,
        on: true,
    },
    Rule {
        name: "RapidFire",
        group: 5,
        on: true,
    },
    Rule {
        name: "ReadsAndWrites",
        group: 11,
        on: true,
    },
    Rule {
        name: "RealTrouper",
        group: 12,
        on: true,
    },
    Rule {
        name: "Really",
        group: 1,
        on: true,
    },
    Rule {
        name: "ReasonForDoing",
        group: 11,
        on: true,
    },
    Rule {
        name: "RedundantAcronyms",
        group: 10,
        on: true,
    },
    Rule {
        name: "RedundantAdditiveAdverbs",
        group: 10,
        on: true,
    },
    Rule {
        name: "RedundantAlmostNearly",
        group: 10,
        on: true,
    },
    Rule {
        name: "RedundantFirsts",
        group: 12,
        on: true,
    },
    Rule {
        name: "RedundantIIRC",
        group: 10,
        on: true,
    },
    Rule {
        name: "RedundantPretty",
        group: 10,
        on: true,
    },
    Rule {
        name: "RedundantProgressiveComparative",
        group: 10,
        on: true,
    },
    Rule {
        name: "RedundantSelf",
        group: 10,
        on: true,
    },
    Rule {
        name: "RedundantSuperlatives",
        group: 3,
        on: true,
    },
    Rule {
        name: "RedundantThat",
        group: 10,
        on: true,
    },
    Rule {
        name: "Regardless",
        group: 2,
        on: true,
    },
    Rule {
        name: "RegimenRegiment",
        group: 12,
        on: true,
    },
    Rule {
        name: "Regionalisms",
        group: 13,
        on: true,
    },
    Rule {
        name: "RegularIrregulars",
        group: 9,
        on: true,
    },
    Rule {
        name: "RelayOnForRely",
        group: 11,
        on: true,
    },
    Rule {
        name: "RepeatedWords",
        group: 10,
        on: true,
    },
    Rule {
        name: "Respond",
        group: 12,
        on: true,
    },
    Rule {
        name: "ResponsibilityFor",
        group: 3,
        on: true,
    },
    Rule {
        name: "ResponsibleFor",
        group: 11,
        on: true,
    },
    Rule {
        name: "ReverseEngineer",
        group: 11,
        on: true,
    },
    Rule {
        name: "RifeWith",
        group: 12,
        on: true,
    },
    Rule {
        name: "RightClick",
        group: 12,
        on: true,
    },
    Rule {
        name: "RiseTheQuestion",
        group: 3,
        on: true,
    },
    Rule {
        name: "RiseTheRanks",
        group: 12,
        on: true,
    },
    Rule {
        name: "RoadMap",
        group: 8,
        on: true,
    },
    Rule {
        name: "RogueRouge",
        group: 12,
        on: true,
    },
    Rule {
        name: "RollerSkated",
        group: 12,
        on: true,
    },
    Rule {
        name: "Roundabout",
        group: 2,
        on: true,
    },
    Rule {
        name: "RulesOfThumb",
        group: 11,
        on: true,
    },
    Rule {
        name: "RunIntoProblemsOrTrouble",
        group: 12,
        on: true,
    },
    Rule {
        name: "SafeToSave",
        group: 12,
        on: true,
    },
    Rule {
        name: "SameAs",
        group: 11,
        on: true,
    },
    Rule {
        name: "SaveToSafe",
        group: 12,
        on: true,
    },
    Rule {
        name: "ScantilyClad",
        group: 12,
        on: true,
    },
    Rule {
        name: "ScapeGoat",
        group: 3,
        on: true,
    },
    Rule {
        name: "SeamToSeem",
        group: 3,
        on: true,
    },
    Rule {
        name: "SeemsLikeAdjective",
        group: 10,
        on: true,
    },
    Rule {
        name: "SeizeControlOf",
        group: 3,
        on: true,
    },
    Rule {
        name: "SendAnEmailTo",
        group: 10,
        on: true,
    },
    Rule {
        name: "SentenceCapitalization",
        group: 4,
        on: true,
    },
    Rule {
        name: "SetABadExample",
        group: 12,
        on: true,
    },
    Rule {
        name: "ShootOneselfInTheFoot",
        group: 14,
        on: true,
    },
    Rule {
        name: "Shortcoming",
        group: 2,
        on: true,
    },
    Rule {
        name: "Shortcomings",
        group: 2,
        on: true,
    },
    Rule {
        name: "ShowCase",
        group: 2,
        on: true,
    },
    Rule {
        name: "ShutdownVerb",
        group: 11,
        on: true,
    },
    Rule {
        name: "SideTangent",
        group: 10,
        on: true,
    },
    Rule {
        name: "SimilarLike",
        group: 12,
        on: true,
    },
    Rule {
        name: "SimpleGrammatical",
        group: 12,
        on: true,
    },
    Rule {
        name: "SimplePastToPastParticiple",
        group: 11,
        on: true,
    },
    Rule {
        name: "SinceDuration",
        group: 6,
        on: true,
    },
    Rule {
        name: "SingleBe",
        group: 11,
        on: true,
    },
    Rule {
        name: "Skyrocket",
        group: 3,
        on: true,
    },
    Rule {
        name: "SlipperySlope",
        group: 12,
        on: true,
    },
    Rule {
        name: "SneakPeekPreview",
        group: 12,
        on: true,
    },
    Rule {
        name: "SneakingSuspicion",
        group: 12,
        on: true,
    },
    Rule {
        name: "SomeOfThe",
        group: 9,
        on: true,
    },
    Rule {
        name: "SomeWithoutArticle",
        group: 11,
        on: true,
    },
    Rule {
        name: "Somebody",
        group: 2,
        on: true,
    },
    Rule {
        name: "SomebodyElses",
        group: 11,
        on: true,
    },
    Rule {
        name: "Somehow",
        group: 2,
        on: true,
    },
    Rule {
        name: "Someone",
        group: 2,
        on: true,
    },
    Rule {
        name: "SomethingIs",
        group: 12,
        on: true,
    },
    Rule {
        name: "SomewhatSomething",
        group: 12,
        on: true,
    },
    Rule {
        name: "Somewhere",
        group: 2,
        on: true,
    },
    Rule {
        name: "SoonToBe",
        group: 12,
        on: true,
    },
    Rule {
        name: "SoonerOrLater",
        group: 12,
        on: true,
    },
    Rule {
        name: "SoughtAfter",
        group: 12,
        on: true,
    },
    Rule {
        name: "Spaces",
        group: 5,
        on: true,
    },
    Rule {
        name: "SpecialAttention",
        group: 9,
        on: true,
    },
    Rule {
        name: "SpellCheck",
        group: 9,
        on: true,
    },
    Rule {
        name: "SpelledNumbers",
        group: 6,
        on: false,
    },
    Rule {
        name: "SpinalChord",
        group: 9,
        on: true,
    },
    Rule {
        name: "SplitWords",
        group: 8,
        on: true,
    },
    Rule {
        name: "Starving",
        group: 10,
        on: true,
    },
    Rule {
        name: "StateOfTheArt",
        group: 8,
        on: true,
    },
    Rule {
        name: "StatuteOfLimitations",
        group: 12,
        on: true,
    },
    Rule {
        name: "Straightforward",
        group: 2,
        on: true,
    },
    Rule {
        name: "StrikeChord",
        group: 9,
        on: true,
    },
    Rule {
        name: "StrikeOfGenius",
        group: 9,
        on: true,
    },
    Rule {
        name: "StrikeOfLuck",
        group: 9,
        on: true,
    },
    Rule {
        name: "SubjectAndObjectPronoun",
        group: 12,
        on: true,
    },
    Rule {
        name: "SubjectPronoun",
        group: 7,
        on: true,
    },
    Rule {
        name: "SubjunctiveWasToWere",
        group: 3,
        on: true,
    },
    Rule {
        name: "SuchShame",
        group: 12,
        on: true,
    },
    Rule {
        name: "SufficeItToSay",
        group: 12,
        on: true,
    },
    Rule {
        name: "SufficientEnough",
        group: 10,
        on: true,
    },
    Rule {
        name: "SummarySummery",
        group: 9,
        on: true,
    },
    Rule {
        name: "SupposedTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "Surreality",
        group: 12,
        on: true,
    },
    Rule {
        name: "TakeALookTo",
        group: 11,
        on: true,
    },
    Rule {
        name: "TakeCareOf",
        group: 11,
        on: true,
    },
    Rule {
        name: "TakeControlOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "TakeItPersonally",
        group: 12,
        on: true,
    },
    Rule {
        name: "TakeMedicine",
        group: 11,
        on: true,
    },
    Rule {
        name: "TakePrideIn",
        group: 12,
        on: true,
    },
    Rule {
        name: "TalkToYouLater",
        group: 1,
        on: true,
    },
    Rule {
        name: "TenantTenet",
        group: 9,
        on: true,
    },
    Rule {
        name: "TendTo",
        group: 12,
        on: true,
    },
    Rule {
        name: "Tenfold",
        group: 2,
        on: true,
    },
    Rule {
        name: "ThanksALot",
        group: 11,
        on: true,
    },
    Rule {
        name: "ThatChallenged",
        group: 12,
        on: true,
    },
    Rule {
        name: "ThatThan",
        group: 11,
        on: true,
    },
    Rule {
        name: "ThatThis",
        group: 9,
        on: true,
    },
    Rule {
        name: "ThatWhich",
        group: 11,
        on: true,
    },
    Rule {
        name: "The",
        group: 9,
        on: true,
    },
    Rule {
        name: "TheAllThe",
        group: 10,
        on: true,
    },
    Rule {
        name: "TheAnother",
        group: 11,
        on: true,
    },
    Rule {
        name: "TheDifferenceBetween",
        group: 12,
        on: true,
    },
    Rule {
        name: "TheEntiretyOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "TheHowWhy",
        group: 14,
        on: true,
    },
    Rule {
        name: "TheLastDays",
        group: 12,
        on: true,
    },
    Rule {
        name: "TheMy",
        group: 7,
        on: true,
    },
    Rule {
        name: "ThePointFor",
        group: 14,
        on: true,
    },
    Rule {
        name: "TheProperNounPossessive",
        group: 4,
        on: true,
    },
    Rule {
        name: "TheTheToThatThe",
        group: 9,
        on: true,
    },
    Rule {
        name: "TheWhetherWeather",
        group: 12,
        on: true,
    },
    Rule {
        name: "TheirToThere",
        group: 7,
        on: true,
    },
    Rule {
        name: "TheirToTheyre",
        group: 7,
        on: true,
    },
    Rule {
        name: "Themself",
        group: 12,
        on: true,
    },
    Rule {
        name: "ThenThan",
        group: 11,
        on: true,
    },
    Rule {
        name: "There",
        group: 2,
        on: true,
    },
    Rule {
        name: "ThereAfterCompound",
        group: 8,
        on: true,
    },
    Rule {
        name: "ThereIsAgreement",
        group: 11,
        on: true,
    },
    Rule {
        name: "ThereMissingIsClause",
        group: 11,
        on: true,
    },
    Rule {
        name: "ThereOwn",
        group: 7,
        on: true,
    },
    Rule {
        name: "ThereToTheir",
        group: 7,
        on: true,
    },
    Rule {
        name: "Therefore",
        group: 2,
        on: true,
    },
    Rule {
        name: "Therein",
        group: 2,
        on: true,
    },
    Rule {
        name: "Theres",
        group: 7,
        on: true,
    },
    Rule {
        name: "Thereupon",
        group: 2,
        on: true,
    },
    Rule {
        name: "ThesesThese",
        group: 14,
        on: true,
    },
    Rule {
        name: "TheyToThem",
        group: 7,
        on: true,
    },
    Rule {
        name: "TheyreConfusions",
        group: 7,
        on: true,
    },
    Rule {
        name: "TheyreToTheir",
        group: 7,
        on: true,
    },
    Rule {
        name: "ThieveNoun",
        group: 9,
        on: true,
    },
    Rule {
        name: "ThingThink",
        group: 14,
        on: true,
    },
    Rule {
        name: "ThinkKnowOff",
        group: 11,
        on: true,
    },
    Rule {
        name: "ThisTypeOfThing",
        group: 14,
        on: true,
    },
    Rule {
        name: "ThoughThought",
        group: 14,
        on: true,
    },
    Rule {
        name: "ThoughtProcess",
        group: 9,
        on: true,
    },
    Rule {
        name: "ThreatenVerb",
        group: 11,
        on: true,
    },
    Rule {
        name: "ThriveOn",
        group: 11,
        on: true,
    },
    Rule {
        name: "ThrowAway",
        group: 14,
        on: true,
    },
    Rule {
        name: "ThrowBabyWithBathwater",
        group: 12,
        on: true,
    },
    Rule {
        name: "ThrowRubbish",
        group: 14,
        on: true,
    },
    Rule {
        name: "TickingTimeClock",
        group: 6,
        on: true,
    },
    Rule {
        name: "TillDate",
        group: 12,
        on: true,
    },
    Rule {
        name: "ToAdverb",
        group: 12,
        on: true,
    },
    Rule {
        name: "ToBackOut",
        group: 12,
        on: true,
    },
    Rule {
        name: "ToBeFair",
        group: 1,
        on: true,
    },
    Rule {
        name: "ToBeHonest",
        group: 1,
        on: true,
    },
    Rule {
        name: "ToDoHyphen",
        group: 5,
        on: true,
    },
    Rule {
        name: "ToGreatLengths",
        group: 11,
        on: true,
    },
    Rule {
        name: "ToLoseTooLoose",
        group: 9,
        on: true,
    },
    Rule {
        name: "ToNoAvail",
        group: 12,
        on: true,
    },
    Rule {
        name: "ToSomeDegree",
        group: 6,
        on: true,
    },
    Rule {
        name: "ToTheMannerBorn",
        group: 12,
        on: true,
    },
    Rule {
        name: "ToTo",
        group: 14,
        on: true,
    },
    Rule {
        name: "ToTooIdioms",
        group: 3,
        on: true,
    },
    Rule {
        name: "ToTwoToo",
        group: 14,
        on: true,
    },
    Rule {
        name: "ToWorryAbout",
        group: 11,
        on: true,
    },
    Rule {
        name: "TomorrowPossessiveModifier",
        group: 11,
        on: true,
    },
    Rule {
        name: "TongueInCheek",
        group: 12,
        on: true,
    },
    Rule {
        name: "TooTo",
        group: 3,
        on: true,
    },
    Rule {
        name: "ToteTout",
        group: 12,
        on: true,
    },
    Rule {
        name: "Touristic",
        group: 13,
        on: true,
    },
    Rule {
        name: "Towards",
        group: 10,
        on: true,
    },
    Rule {
        name: "Tradeoff",
        group: 2,
        on: true,
    },
    Rule {
        name: "TransposedSpace",
        group: 5,
        on: true,
    },
    Rule {
        name: "TrialAndError",
        group: 9,
        on: true,
    },
    Rule {
        name: "TrueToWord",
        group: 10,
        on: true,
    },
    Rule {
        name: "TrustIn",
        group: 12,
        on: true,
    },
    Rule {
        name: "TruthToTheFact",
        group: 10,
        on: true,
    },
    Rule {
        name: "TryOnesHandAt",
        group: 11,
        on: true,
    },
    Rule {
        name: "TryOnesLuck",
        group: 11,
        on: true,
    },
    Rule {
        name: "TuffEnough",
        group: 9,
        on: true,
    },
    Rule {
        name: "TumblrNames",
        group: 0,
        on: true,
    },
    Rule {
        name: "TurnItOff",
        group: 9,
        on: true,
    },
    Rule {
        name: "USUniversities",
        group: 0,
        on: true,
    },
    Rule {
        name: "UnclosedQuotes",
        group: 5,
        on: true,
    },
    Rule {
        name: "Underclock",
        group: 2,
        on: true,
    },
    Rule {
        name: "UnderneathOf",
        group: 12,
        on: true,
    },
    Rule {
        name: "UnitedOrganizations",
        group: 0,
        on: true,
    },
    Rule {
        name: "Unless",
        group: 12,
        on: true,
    },
    Rule {
        name: "UpdatePlaceNames",
        group: 12,
        on: true,
    },
    Rule {
        name: "Upset",
        group: 2,
        on: true,
    },
    Rule {
        name: "Upward",
        group: 2,
        on: true,
    },
    Rule {
        name: "UseEllipsisCharacter",
        group: 5,
        on: true,
    },
    Rule {
        name: "UseTitleCase",
        group: 4,
        on: true,
    },
    Rule {
        name: "UseToUsedTo",
        group: 3,
        on: true,
    },
    Rule {
        name: "VerbToAdjective",
        group: 11,
        on: true,
    },
    Rule {
        name: "VerseAsVerb",
        group: 3,
        on: true,
    },
    Rule {
        name: "VeryKnown",
        group: 12,
        on: true,
    },
    Rule {
        name: "VeryLess",
        group: 3,
        on: true,
    },
    Rule {
        name: "VeryMuchSo",
        group: 11,
        on: true,
    },
    Rule {
        name: "VeryUnique",
        group: 10,
        on: true,
    },
    Rule {
        name: "ViceVersa",
        group: 12,
        on: true,
    },
    Rule {
        name: "ViciousCircle",
        group: 14,
        on: true,
    },
    Rule {
        name: "ViciousCircleOrCycle",
        group: 14,
        on: false,
    },
    Rule {
        name: "ViciousCycle",
        group: 14,
        on: false,
    },
    Rule {
        name: "WaistWaste",
        group: 12,
        on: true,
    },
    Rule {
        name: "Wanna",
        group: 10,
        on: true,
    },
    Rule {
        name: "WantBe",
        group: 11,
        on: true,
    },
    Rule {
        name: "WasAloud",
        group: 12,
        on: true,
    },
    Rule {
        name: "WasComprisedOf",
        group: 10,
        on: true,
    },
    Rule {
        name: "WaveFunction",
        group: 12,
        on: true,
    },
    Rule {
        name: "WayTooAdjective",
        group: 10,
        on: true,
    },
    Rule {
        name: "WayWithWhich",
        group: 10,
        on: true,
    },
    Rule {
        name: "WeSeeUs",
        group: 11,
        on: true,
    },
    Rule {
        name: "WebScraping",
        group: 12,
        on: true,
    },
    Rule {
        name: "WellBeing",
        group: 5,
        on: true,
    },
    Rule {
        name: "WellEducated",
        group: 12,
        on: true,
    },
    Rule {
        name: "WellKept",
        group: 12,
        on: true,
    },
    Rule {
        name: "WentAheadAndAgreement",
        group: 11,
        on: true,
    },
    Rule {
        name: "WereWhere",
        group: 7,
        on: true,
    },
    Rule {
        name: "Whatsoever",
        group: 2,
        on: true,
    },
    Rule {
        name: "Whereas",
        group: 14,
        on: true,
    },
    Rule {
        name: "Whereupon",
        group: 2,
        on: true,
    },
    Rule {
        name: "WhetYourAppetite",
        group: 7,
        on: true,
    },
    Rule {
        name: "WholeEntire",
        group: 3,
        on: true,
    },
    Rule {
        name: "WhomSubjectOfVerb",
        group: 7,
        on: true,
    },
    Rule {
        name: "WidelyAccepted",
        group: 10,
        on: true,
    },
    Rule {
        name: "Widespread",
        group: 2,
        on: true,
    },
    Rule {
        name: "WillContain",
        group: 11,
        on: true,
    },
    Rule {
        name: "WillGonna",
        group: 11,
        on: true,
    },
    Rule {
        name: "WillNonLemma",
        group: 11,
        on: true,
    },
    Rule {
        name: "WinPrize",
        group: 12,
        on: true,
    },
    Rule {
        name: "WishCould",
        group: 12,
        on: true,
    },
    Rule {
        name: "WithOpenArms",
        group: 12,
        on: true,
    },
    Rule {
        name: "Without",
        group: 2,
        on: true,
    },
    Rule {
        name: "WithoutOut",
        group: 9,
        on: true,
    },
    Rule {
        name: "WokVerbTypo",
        group: 8,
        on: true,
    },
    Rule {
        name: "WordPressDotcom",
        group: 4,
        on: true,
    },
    Rule {
        name: "Worldwide",
        group: 2,
        on: true,
    },
    Rule {
        name: "WorseOrWorst",
        group: 3,
        on: true,
    },
    Rule {
        name: "WorstCaseScenario",
        group: 5,
        on: true,
    },
    Rule {
        name: "WorthToDo",
        group: 12,
        on: true,
    },
    Rule {
        name: "Worthwhile",
        group: 2,
        on: true,
    },
    Rule {
        name: "WouldNeverHave",
        group: 11,
        on: true,
    },
    Rule {
        name: "WreakHavoc",
        group: 3,
        on: true,
    },
    Rule {
        name: "WrongApostrophe",
        group: 5,
        on: true,
    },
    Rule {
        name: "WrongNegative",
        group: 11,
        on: true,
    },
    Rule {
        name: "WroteToRote",
        group: 3,
        on: true,
    },
    Rule {
        name: "WroughtIron",
        group: 12,
        on: true,
    },
    Rule {
        name: "YeaToYeah",
        group: 4,
        on: true,
    },
    Rule {
        name: "YehToYeah",
        group: 4,
        on: true,
    },
    Rule {
        name: "YourOutClauseAgreement",
        group: 7,
        on: true,
    },
    Rule {
        name: "YourPredicateAdjective",
        group: 7,
        on: true,
    },
    Rule {
        name: "Yourself",
        group: 7,
        on: true,
    },
];
