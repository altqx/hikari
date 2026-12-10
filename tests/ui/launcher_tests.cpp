#include "hikari/app/launcher.h"
#include "hikari/app/startup_look.h"
#include "theme.h"

#include <QtTest>

#include <string_view>

using namespace hikari;
namespace launcher = app::launcher;

namespace {

launcher::Look lookOf(ui::theme::Code code)
{
    const auto defaults = ui::theme::choiceFrom([](const char *) { return QVariant(); });
    const ui::theme::Type type = ui::theme::typeOf(ui::theme::codeName(code));
    const auto look = launcher::parseLook(app::startupLook(ui::theme::resolve(code, defaults), type).toStdString());
    return look.value_or(launcher::Look{});
}

}

class LauncherTests : public QObject {
    Q_OBJECT

private slots:
    void firstStartLooksMatchTheDefaultThemes()
    {
        const launcher::Look dark = lookOf(ui::theme::Code::Dark);
        const launcher::Look light = lookOf(ui::theme::Code::Light);
        const launcher::Look hcDark = lookOf(ui::theme::Code::HighContrastBlack);
        const launcher::Look hcLight = lookOf(ui::theme::Code::HighContrastWhite);
        QVERIFY(dark == launcher::kDarkLook);
        QVERIFY(light == launcher::kLightLook);
        QCOMPARE(launcher::artFor(dark), std::optional(launcher::ArtVariant::Dark));
        QCOMPARE(launcher::artFor(light), std::optional(launcher::ArtVariant::Light));
        QCOMPARE(hcDark.type, std::optional(launcher::ThemeType::HighContrastDark));
        QCOMPARE(hcLight.type, std::optional(launcher::ThemeType::HighContrastLight));
        QVERIFY(!launcher::artFor(hcDark).has_value());
        QVERIFY(!launcher::artFor(hcLight).has_value());
    }

    void artFollowsThemeTypeAndFallsBackToLuminance()
    {
        const auto beta5Dark = launcher::parseLook("#171B20 #E8EDF2 #A5B1BD");
        QVERIFY(beta5Dark.has_value());
        QVERIFY(!beta5Dark->type.has_value());
        QCOMPARE(launcher::artFor(*beta5Dark), std::optional(launcher::ArtVariant::Dark));

        const auto oldLight = launcher::parseLook("#E5E9EC #1E2329 #56616C");
        QVERIFY(oldLight.has_value());
        QVERIFY(!oldLight->type.has_value());
        QCOMPARE(launcher::artFor(*oldLight), std::optional(launcher::ArtVariant::Light));

        const auto pluginDark = launcher::parseLook("#221828 #E8E0F0 #9E92AB dark\n");
        QVERIFY(pluginDark.has_value());
        QCOMPARE(pluginDark->type, std::optional(launcher::ThemeType::Dark));
        QCOMPARE(launcher::artFor(*pluginDark), std::optional(launcher::ArtVariant::Dark));

        const auto pluginLight = launcher::parseLook("#F4EFE6 #201D18 #6B6256 light\n");
        QVERIFY(pluginLight.has_value());
        QCOMPARE(pluginLight->type, std::optional(launcher::ThemeType::Light));
        QCOMPARE(launcher::artFor(*pluginLight), std::optional(launcher::ArtVariant::Light));

        const auto hcDark = launcher::parseLook("#181B20 #FFFFFF #CCCCCC highContrastDark\n");
        QVERIFY(hcDark.has_value());
        QCOMPARE(hcDark->type, std::optional(launcher::ThemeType::HighContrastDark));
        QVERIFY(!launcher::artFor(*hcDark).has_value());

        const auto hcLight = launcher::parseLook("#EEF0F3 #000000 #333333 highContrastLight\n");
        QVERIFY(hcLight.has_value());
        QCOMPARE(hcLight->type, std::optional(launcher::ThemeType::HighContrastLight));
        QVERIFY(!launcher::artFor(*hcLight).has_value());
    }

    void aDamagedLookIsRefused()
    {
        QVERIFY(!launcher::parseLook(""));
        QVERIFY(!launcher::parseLook("#171b20 #e8edf2"));
        QVERIFY(!launcher::parseLook("#171b20 #e8edf2 #a5b1bg"));
        QVERIFY(!launcher::parseLook("171b20 #e8edf2 #a5b1bd"));
        QVERIFY(launcher::parseLook("#171B20 #e8edf2\r\n#a5b1bd\n"));
    }

    void onlyWindowStartsShowTheSplash()
    {
        using Args = std::initializer_list<std::string_view>;
        const auto starts = [](Args args) { return launcher::startsWindow(std::span(args.begin(), args.size())); };
        QVERIFY(starts(Args{}));
        QVERIFY(starts(Args{"a.ass", "b.mkv"}));
        QVERIFY(starts(Args{"--hikari-health=x", "a.ass"}));
        QVERIFY(starts(Args{"a.ass", "--hikari-apply-update"}));
        QVERIFY(!starts(Args{"--version"}));
        QVERIFY(!starts(Args{"--export-docs", "out"}));
        QVERIFY(!starts(Args{"--export-docs=out"}));
        QVERIFY(!starts(Args{"--test-plugin", "my-plugin", "tests.jsonl"}));
        QVERIFY(!starts(Args{"--hikari-apply-update", "1.0.0", "setup.exe", "42", "1"}));
    }
};

QTEST_GUILESS_MAIN(LauncherTests)
#include "launcher_tests.moc"
