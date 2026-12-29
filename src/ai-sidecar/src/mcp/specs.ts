import fontsAndStyles from "../../specs/fonts-and-styles.md" with { type: "text" };
import hss from "../../specs/hss.md" with { type: "text" };
import karaokeTemplates from "../../specs/karaoke-templates.md" with { type: "text" };
import motionAndPerspective from "../../specs/motion-and-perspective.md" with { type: "text" };
import muxAndBurn from "../../specs/mux-and-burn.md" with { type: "text" };
import nodeEditor from "../../specs/node-editor.md" with { type: "text" };

export interface SpecDoc {
    readonly topic: string;
    readonly uri: string;
    readonly name: string;
    readonly title: string;
    readonly description: string;
    readonly mimeType: "text/markdown";
    readonly text: string;
}

export const kSpecDocs: readonly SpecDoc[] = [
    {
        topic: "hss",
        title: "Spec: .hss Format (v1)",
        description: "Authoritative .hss syntax, blocks, IDs, includes, generators, inline styles, image digests, mux profiles, and comments.",
        text: hss,
    },
    {
        topic: "node-editor",
        title: "Spec: Node Editor & Procedural Textures",
        description: "Graph JSON schema, ports, procedural textures, textures.image (#1626), output.build, tags.move path_expression, groups, and .hss embedding.",
        text: nodeEditor,
    },
    {
        topic: "motion-and-perspective",
        title: "Spec: Motion Data & 4-Point Perspective Pinning",
        description: "After Effects 6.0 motion-data, [motion] blocks, polynomial track extension, 4-point perspective pinning, and tracking workflow.",
        text: motionAndPerspective,
    },
    {
        topic: "karaoke-templates",
        title: "Spec: Karaoke Templates & Generators",
        description: "Syllables, highlights, furigana, inline_fx, [karaoke]/[template] .hss blocks, templater flavors, variables, and retime().",
        text: karaokeTemplates,
    },
    {
        topic: "fonts-and-styles",
        title: "Spec: Fonts & ASS Styles",
        description: "ASS V4+ Style fields, .hss [style] mapping, renderer-verified font collection, glyph coverage, fallback, fsType, and subsetting.",
        text: fontsAndStyles,
    },
    {
        topic: "mux-and-burn",
        title: "Spec: MKV Muxing, Cut-and-Mux & Hardsub Burn-in",
        description: "MKVToolNix mux recipes, presets, deterministic seeding, lossless --split cut-and-mux, and libass vs VSFilterMod hardsub burn-in.",
        text: muxAndBurn,
    },
].map((spec) => ({
    ...spec,
    uri: `hikari://spec/${spec.topic}`,
    name: `spec-${spec.topic}`,
    mimeType: "text/markdown",
}));

const kSpecByTopic = new Map(kSpecDocs.map((doc) => [doc.topic, doc]));

export function findSpec(topic: string): SpecDoc | undefined {
    return kSpecByTopic.get(topic);
}
