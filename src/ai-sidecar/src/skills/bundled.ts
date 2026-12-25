import bulkCodeEditPatterns from "../../skills/bulk-code-edit/references/patterns.md" with { type: "text" };
import bulkCodeEdit from "../../skills/bulk-code-edit/SKILL.md" with { type: "text" };
import episodeSwarmHonyaProtocol from "../../skills/episode-swarm/references/honya-protocol.md" with { type: "text" };
import episodeSwarmRoles from "../../skills/episode-swarm/references/roles.md" with { type: "text" };
import episodeSwarmWorkflowQa from "../../skills/episode-swarm/references/workflow-and-qa.md" with { type: "text" };
import episodeSwarm from "../../skills/episode-swarm/SKILL.md" with { type: "text" };
import fontsStylesAndCollection from "../../skills/fonts-and-typography/references/styles-and-collection.md" with { type: "text" };
import fontsAndTypography from "../../skills/fonts-and-typography/SKILL.md" with { type: "text" };
import hssBlocks from "../../skills/hss-authoring/references/blocks.md" with { type: "text" };
import hssAuthoring from "../../skills/hss-authoring/SKILL.md" with { type: "text" };
import karaokeLanguage from "../../skills/karaoke-templater/references/language.md" with { type: "text" };
import karaoke from "../../skills/karaoke-templater/SKILL.md" with { type: "text" };
import nodeEditorTextures from "../../skills/node-editor/references/textures-and-modifiers.md" with { type: "text" };
import nodeEditor from "../../skills/node-editor/SKILL.md" with { type: "text" };
import translationHonya from "../../skills/translation/references/honya-workflow.md" with { type: "text" };
import translation from "../../skills/translation/SKILL.md" with { type: "text" };
import typesettingMotion from "../../skills/typesetting/references/motion-and-perspective.md" with { type: "text" };
import typesettingTags from "../../skills/typesetting/references/tags.md" with { type: "text" };
import typesetting from "../../skills/typesetting/SKILL.md" with { type: "text" };
import videoMuxBurnRef from "../../skills/video-cut-mux-burn/references/mux-and-burn.md" with { type: "text" };
import videoCutMuxBurn from "../../skills/video-cut-mux-burn/SKILL.md" with { type: "text" };

export interface BundledSkill {
    folder: string;
    /** By path in the folder, SKILL.md among them. */
    files: Readonly<Record<string, string>>;
}

/** Every file under skills/; a test fails when one is left out. */
export const kBundledSkills: readonly BundledSkill[] = [
    {
        folder: "bulk-code-edit",
        files: {
            "SKILL.md": bulkCodeEdit,
            "references/patterns.md": bulkCodeEditPatterns,
        },
    },
    {
        folder: "episode-swarm",
        files: {
            "SKILL.md": episodeSwarm,
            "references/honya-protocol.md": episodeSwarmHonyaProtocol,
            "references/roles.md": episodeSwarmRoles,
            "references/workflow-and-qa.md": episodeSwarmWorkflowQa,
        },
    },
    {
        folder: "fonts-and-typography",
        files: {
            "SKILL.md": fontsAndTypography,
            "references/styles-and-collection.md": fontsStylesAndCollection,
        },
    },
    {
        folder: "hss-authoring",
        files: {
            "SKILL.md": hssAuthoring,
            "references/blocks.md": hssBlocks,
        },
    },
    {
        folder: "karaoke-templater",
        files: {
            "SKILL.md": karaoke,
            "references/language.md": karaokeLanguage,
        },
    },
    {
        folder: "node-editor",
        files: {
            "SKILL.md": nodeEditor,
            "references/textures-and-modifiers.md": nodeEditorTextures,
        },
    },
    {
        folder: "translation",
        files: {
            "SKILL.md": translation,
            "references/honya-workflow.md": translationHonya,
        },
    },
    {
        folder: "typesetting",
        files: {
            "SKILL.md": typesetting,
            "references/motion-and-perspective.md": typesettingMotion,
            "references/tags.md": typesettingTags,
        },
    },
    {
        folder: "video-cut-mux-burn",
        files: {
            "SKILL.md": videoCutMuxBurn,
            "references/mux-and-burn.md": videoMuxBurnRef,
        },
    },
];
