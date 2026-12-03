set -u; mkdir -p out/logs; B=out/build/remote
#T="hikari_ui_shell_tests hikari_ui_grammar_tests hikari_ui_saved_layouts_tests hikari_ui_template_editor_shell_tests hikari_ui_crash_report_session_tests hikari_ui_automation_dialog_tests hikari_ui_automation_submenus_tests hikari_ui_automation_repeat_tests hikari_ui_karaoke_preset_tests hikari_ui_popup_kit_tests hikari_ui_typesetting_preset_tests hikari_ui_translation_preset_tests"
R=$PWD/out/gated; rm -rf $R; mkdir -p $R; : > out/logs/gated.summary
run(){ bin=$1; fn=$2; d=$R/$bin/$fn; mkdir -p $d; p=$(mktemp -d)
  export HIKARI_SURFACE_SHOT_DIR=$d HIKARI_SETTINGS_SHOT_DIR=$d HIKARI_PU7_SHOT_DIR=$d HIKARI_AUTOMATION_SHOT_DIR=$d HIKARI_TEMPLATE_SHOT_DIR=$d HIKARI_DIALOG_SHOT_DIR=$d HIKARI_E4_SHOT_DIR=$d HIKARI_LANGUAGE_SHOT_DIR=$d HIKARI_RESOLUTION_SHOT_DIR=$d HIKARI_STATUS_SHOT_DIR=$d HIKARI_PLUGIN_SHOT_DIR=$d HIKARI_AREA9_SHOT_DIR=$d HIKARI_TAG_SHOT_DIR=$d
  XDG_CONFIG_HOME=$p/c XDG_DATA_HOME=$p/d XDG_CACHE_HOME=$p/k timeout 1800 xvfb-run -a -s "-screen 0 1920x1200x24" $B/tests/ui/hikari_ui_$bin $fn > out/logs/g-$bin-$fn.log 2>&1
  echo "$bin $fn rc=$? files=$(find $d -type f | wc -l)" >> out/logs/gated.summary; rm -rf $p; }
for fn in automationProgressScreenshots automationPanelScreenshots userFolderScreenshots audioPanelScreenshots videoAndAudioMenuScreenshots pu6Screenshots shiftTimesScreenshots styleManagerScreenshots settingsWindowScreenshots gettingStartedScreenshots contextMenuScreenshots kanjiTimerScreenshots nodeAddScreenshots audioTapScreenshots pluginMarketplaceScreenshots pluginPanelScreenshots pu2Screenshots fontPopupsScreenshots visualPerspectiveScreenshots visualDrawingScreenshots visualShifterAndTagsScreenshots visualToolbarAdaptiveScreenshots; do run shell_tests $fn; done
run grammar_tests screenshots; run saved_layouts_tests surfaceScreenshots
run template_editor_shell_tests screenshots; run template_editor_shell_tests presetScreenshots
for fn in crashWindowSendsOnlyOnSendReport freezeNoticeOpensReportAFreeze reportIssueOpensTheFilledForm; do run crash_report_session_tests $fn; done
run automation_dialog_tests screenshots; run automation_submenus_tests screenshots; run automation_repeat_tests screenshots
run karaoke_preset_tests karaokeScreenshots; run popup_kit_tests kitScreenshots
run typesetting_preset_tests typesettingScreenshots; run translation_preset_tests tagsFromOriginalScreenshots
cat out/logs/gated.summary; df -h / | tail -1
