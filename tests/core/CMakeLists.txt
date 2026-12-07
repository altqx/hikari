hikari_add_gtest(hikari_core_time_tests SOURCES time_tests.cpp
    LIBRARIES hikari_core Qt6::Core LABELS core)
target_compile_definitions(hikari_core_time_tests PRIVATE
    HIKARI_FIXTURE_DIR="${PROJECT_SOURCE_DIR}/docs/fixtures/approved-departures"
    HIKARI_LEGACY_OBSERVATIONS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-observations/run-36591631319/observations.json")

hikari_add_gtest(hikari_core_ass_load_tests SOURCES ass_load_tests.cpp
    LIBRARIES hikari_core Qt6::Core LABELS core)
target_compile_definitions(hikari_core_ass_load_tests PRIVATE
    HIKARI_FIXTURE_DIR="${PROJECT_SOURCE_DIR}/docs/fixtures/approved-departures")

hikari_add_gtest(hikari_core_ass_save_tests SOURCES ass_save_tests.cpp
    LIBRARIES hikari_core Qt6::Core LABELS core)
target_compile_definitions(hikari_core_ass_save_tests PRIVATE
    HIKARI_FIXTURE_DIR="${PROJECT_SOURCE_DIR}/docs/fixtures/approved-departures"
    HIKARI_LEGACY_OUTPUTS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-observations/run-36591631319/outputs")

hikari_add_gtest(hikari_core_hikari_section_tests SOURCES hikari_section_tests.cpp
    LIBRARIES hikari_core Qt6::Core LABELS core)
target_compile_definitions(hikari_core_hikari_section_tests PRIVATE
    HIKARI_SECTION_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/hikari-section")

hikari_add_gtest(hikari_core_project_garbage_tests SOURCES project_garbage_tests.cpp LIBRARIES hikari_core LABELS core)

hikari_add_gtest(hikari_core_extradata_tests SOURCES extradata_tests.cpp LIBRARIES hikari_core LABELS core)
target_compile_definitions(hikari_core_extradata_tests PRIVATE
    HIKARI_EXTRADATA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/aegisub-extradata")

hikari_add_gtest(hikari_core_aegisub_folds_tests SOURCES aegisub_folds_tests.cpp LIBRARIES hikari_core LABELS core)
target_compile_definitions(hikari_core_aegisub_folds_tests PRIVATE
    HIKARI_EXTRADATA_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/aegisub-extradata")

hikari_add_gtest(hikari_core_srt_tests SOURCES srt_tests.cpp LIBRARIES hikari_core Qt6::Core LABELS core)
target_compile_definitions(hikari_core_srt_tests PRIVATE
    HIKARI_FIXTURE_DIR="${PROJECT_SOURCE_DIR}/docs/fixtures/approved-departures"
    HIKARI_CAPTURE_INPUTS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-cases/inputs"
    HIKARI_CRLF_OBSERVATION="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-observations/run-37011681370/outputs/srt-crlf-blank-lines/saved-crlf-two-cues.srt")

hikari_add_gtest(hikari_core_line_format_tests SOURCES line_formats_tests.cpp LIBRARIES hikari_core Qt6::Core LABELS core)
target_compile_definitions(hikari_core_line_format_tests PRIVATE
    HIKARI_FIXTURE_DIR="${PROJECT_SOURCE_DIR}/docs/fixtures/approved-departures")

hikari_add_gtest(hikari_core_style_tests SOURCES style_tests.cpp LIBRARIES hikari_core Qt6::Core LABELS core)
target_compile_definitions(hikari_core_style_tests PRIVATE
    HIKARI_CAPTURE_INPUTS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-cases/inputs"
    HIKARI_C4SSA_OUTPUTS="${PROJECT_SOURCE_DIR}/tests/fixtures/legacy-observations/run-37014681128/outputs/c4-ssa-edge-families")

hikari_add_gtest(hikari_core_text_projection_tests SOURCES text_projection_tests.cpp
    LIBRARIES hikari_core Qt6::Core LABELS core)

hikari_add_gtest(hikari_core_tag_transfer_tests SOURCES tag_transfer_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_grammar_tests SOURCES grammar_tests.cpp LIBRARIES hikari_core LABELS core)

hikari_add_gtest(hikari_core_tag_commands_tests SOURCES tag_commands_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_tag_list_tests SOURCES tag_list_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_snippet_tests SOURCES snippet_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_tag_cleanup_tests SOURCES tag_cleanup_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_cleantags_parity_tests SOURCES cleantags_parity_tests.cpp
    LIBRARIES hikari_core Hikari::luajit LABELS core)
target_compile_definitions(hikari_core_cleantags_parity_tests PRIVATE
    HIKARI_CLEANTAGS_LUA="${PROJECT_SOURCE_DIR}/Automation/automation/Include/cleantags.lua"
    HIKARI_FIXTURES_DIR="${PROJECT_SOURCE_DIR}/tests/fixtures")
hikari_add_gtest(hikari_core_editor_font_colour_tests SOURCES editor_font_colour_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_clipboard_rows_tests SOURCES clipboard_rows_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_conversion_tests SOURCES conversion_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_legacy_regex_tests SOURCES legacy_regex_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_spelling_tests SOURCES spelling_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_spelling_scripts_tests SOURCES spelling_scripts_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_editor_syntax_tests SOURCES editor_syntax_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_matroska_tests SOURCES matroska_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_text_import_tests SOURCES text_import_tests.cpp LIBRARIES hikari_core LABELS core)
hikari_add_gtest(hikari_core_lyrics_import_tests SOURCES lyrics_import_tests.cpp LIBRARIES hikari_core hikari_regex LABELS core)
target_compile_definitions(hikari_core_lyrics_import_tests PRIVATE
    HIKARI_LYRICS_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/lyrics")
hikari_add_gtest(hikari_core_karaoke_checks_tests SOURCES karaoke_checks_tests.cpp LIBRARIES hikari_core LABELS core)
target_compile_definitions(hikari_core_karaoke_checks_tests PRIVATE
    HIKARI_KARAOKE_FIXTURE="${PROJECT_SOURCE_DIR}/tests/fixtures/karaoke/checks.ass")

hikari_add_gtest(hikari_core_colour_space_tests SOURCES colour_space_tests.cpp LIBRARIES hikari_core LABELS core)

hikari_add_gtest(hikari_core_ass_attachments_tests SOURCES ass_attachments_tests.cpp
    LIBRARIES hikari_core Qt6::Core LABELS core)
target_compile_definitions(hikari_core_ass_attachments_tests PRIVATE
    HIKARI_ATTACHMENT_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/attachments")

hikari_add_gtest(hikari_core_export_tests SOURCES export_tests.cpp LIBRARIES hikari_core LABELS core)
target_compile_definitions(hikari_core_export_tests PRIVATE
    HIKARI_EXPORT_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/export")
hikari_add_gtest(hikari_core_srv3_tests SOURCES srv3_tests.cpp srv3_import_tests.cpp LIBRARIES hikari_core LABELS core)
target_compile_definitions(hikari_core_srv3_tests PRIVATE
    HIKARI_EXPORT_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/export"
    HIKARI_IMPORT_FIXTURES="${PROJECT_SOURCE_DIR}/tests/fixtures/import")
if(NOT WIN32)
    find_program(HIKARI_XMLLINT xmllint)
    add_test(NAME Export.TtmlGoldensMatchTheImsc1Schema
        COMMAND "${CMAKE_COMMAND}" "-DXMLLINT=${HIKARI_XMLLINT}"
            "-DSCHEMA=${PROJECT_SOURCE_DIR}/tests/fixtures/export/ttml-schemas/validate.xsd"
            "-DGOLDENS=${PROJECT_SOURCE_DIR}/tests/fixtures/export/golden"
            -P "${CMAKE_CURRENT_SOURCE_DIR}/check_ttml_schema.cmake")
    set_tests_properties(Export.TtmlGoldensMatchTheImsc1Schema PROPERTIES LABELS "core" TIMEOUT 60)
endif()

hikari_add_gtest(hikari_core_document_golden_tests SOURCES document_golden_tests.cpp document_dump.cpp
    LIBRARIES hikari_core LABELS core)
target_compile_definitions(hikari_core_document_golden_tests PRIVATE
    HIKARI_SOURCE_DIR="${PROJECT_SOURCE_DIR}"
    HIKARI_DOCUMENT_GOLDENS="${PROJECT_SOURCE_DIR}/tests/fixtures/document-goldens")
