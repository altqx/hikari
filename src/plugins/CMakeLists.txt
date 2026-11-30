find_package(ZLIB REQUIRED)
set(schema "${PROJECT_SOURCE_DIR}/docs/schemas/hikari-plugin.schema.json")
set(market_schema "${PROJECT_SOURCE_DIR}/docs/schemas/marketplace-index.schema.json")
file(READ "${schema}" HIKARI_PLUGIN_SCHEMA)
file(READ "${market_schema}" HIKARI_MARKETPLACE_SCHEMA)
configure_file(manifest_schema.cpp.in "${CMAKE_CURRENT_BINARY_DIR}/manifest_schema.cpp" @ONLY)
configure_file(marketplace_schema.cpp.in "${CMAKE_CURRENT_BINARY_DIR}/marketplace_schema.cpp" @ONLY)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${schema}" "${market_schema}")

add_library(hikari_plugin_text STATIC text.cpp include/hikari/plugins/text.h)
target_include_directories(hikari_plugin_text PUBLIC include)
target_link_libraries(hikari_plugin_text PUBLIC hikari_api)
hikari_module(hikari_plugin_text ALLOW hikari_api)

add_library(hikari_plugins STATIC archive.cpp include/hikari/plugins/archive.h conditions.cpp manifest.cpp manifest_text.cpp include/hikari/plugins/manifest_text.h marketplace.cpp media.cpp package.cpp project_plugins.cpp qml_imports.cpp registry.cpp installer.cpp
    surface.cpp "${CMAKE_CURRENT_BINARY_DIR}/manifest_schema.cpp" "${CMAKE_CURRENT_BINARY_DIR}/marketplace_schema.cpp")
target_include_directories(hikari_plugins PUBLIC include)
target_link_libraries(hikari_plugins PUBLIC hikari_api hikari_minisign hikari_plugin_text PRIVATE ZLIB::ZLIB hikari_themes)
hikari_module(hikari_plugins ALLOW hikari_api hikari_minisign hikari_plugin_text ZLIB::ZLIB hikari_themes)
