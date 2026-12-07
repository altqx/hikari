#include "hikari/application/audio_devices.h"

#include <gtest/gtest.h>

#include <atomic>
#include <latch>
#include <memory>
#include <mutex>
#include <thread>

using namespace hikari::application;

namespace {

class FakeDevices : public AudioDevicesPort {
public:
    std::vector<SystemOutputDevice> list;
    std::function<void()> changed;

    std::vector<SystemOutputDevice> outputs() const override { return list; }
    void setChangedCallback(std::function<void()> callback) override { changed = std::move(callback); }

    void makeDefault(const std::string &id)
    {
        for (auto &d : list)
            d.isDefault = d.id == id;
        notify();
    }
    void remove(const std::string &id)
    {
        std::erase_if(list, [&](const SystemOutputDevice &d) { return d.id == id; });
        notify();
    }
    void add(SystemOutputDevice device)
    {
        list.push_back(std::move(device));
        notify();
    }
    void notify()
    {
        if (changed)
            changed();
    }
};

const SystemOutputDevice monitor{"{0.0.0.00000000}.{F2906D39}", "22E1W (NVIDIA High Definition Audio)", true};
const SystemOutputDevice headset{"{0.0.0.00000000}.{C244E1FF}", "Speakers (Razer BlackShark V2 X USB)", false};
const SystemOutputDevice spdif{"{0.0.0.00000000}.{BC5B95E8}", "Realtek Digital Output (Realtek(R) Audio)", false};

struct Routing : ::testing::Test {
    FakeDevices devices;
    std::string chosen;
    std::vector<OutputRoute> moves;
    void SetUp() override { devices.list = {monitor, headset}; }
    AudioOutputRouting make()
    {
        return AudioOutputRouting(devices, [this] { return chosen; }, [this](const OutputRoute &r) { moves.push_back(r); });
    }
};

}

TEST(OutputRoute, FollowsTheDefaultUnlessADeviceIsChosen)
{
    const std::vector<SystemOutputDevice> list{monitor, headset};
    EXPECT_EQ(resolveOutputRoute(list, ""), (OutputRoute{monitor.id, monitor.name, true}));
    EXPECT_EQ(resolveOutputRoute(list, headset.id), (OutputRoute{headset.id, headset.name, false}));
    EXPECT_EQ(resolveOutputRoute(list, spdif.id), (OutputRoute{monitor.id, monitor.name, true}));
    auto noDefault = list;
    noDefault[0].isDefault = false;
    EXPECT_EQ(resolveOutputRoute(noDefault, ""), (OutputRoute{monitor.id, monitor.name, true}));
    EXPECT_EQ(resolveOutputRoute({}, headset.id), (OutputRoute{"", "", true}));
}

TEST_F(Routing, ADefaultChangeMovesTheOutputs)
{
    auto routing = make();
    EXPECT_EQ(routing.route(), (OutputRoute{monitor.id, monitor.name, true}));
    EXPECT_TRUE(moves.empty());
    devices.makeDefault(headset.id);
    ASSERT_EQ(moves.size(), 1u);
    EXPECT_EQ(moves.back(), (OutputRoute{headset.id, headset.name, true}));
    devices.notify();
    EXPECT_EQ(moves.size(), 1u);
}

TEST_F(Routing, RemovingTheDeviceInUseMovesToTheNewDefault)
{
    auto routing = make();
    devices.list[0].isDefault = false;
    devices.list[1].isDefault = true;
    devices.remove(monitor.id);
    ASSERT_EQ(moves.size(), 1u);
    EXPECT_EQ(moves.back(), (OutputRoute{headset.id, headset.name, true}));
    devices.remove(headset.id);
    EXPECT_EQ(moves.back(), (OutputRoute{"", "", true}));
}

TEST_F(Routing, OtherDevicesComingAndGoingMoveNothing)
{
    auto routing = make();
    devices.add(spdif);
    devices.remove(spdif.id);
    devices.remove(headset.id);
    EXPECT_TRUE(moves.empty());
}

TEST_F(Routing, AChosenDeviceStaysAndReturns)
{
    chosen = headset.id;
    auto routing = make();
    EXPECT_EQ(routing.route(), (OutputRoute{headset.id, headset.name, false}));
    devices.add(spdif);
    devices.makeDefault(spdif.id);
    EXPECT_TRUE(moves.empty());
    devices.remove(headset.id);
    ASSERT_EQ(moves.size(), 1u);
    EXPECT_EQ(moves.back(), (OutputRoute{spdif.id, spdif.name, true}));
    devices.add(headset);
    ASSERT_EQ(moves.size(), 2u);
    EXPECT_EQ(moves.back(), (OutputRoute{headset.id, headset.name, false}));
}

TEST_F(Routing, AChosenDeviceMissingAtStartFallsBackToTheDefault)
{
    chosen = spdif.id;
    auto routing = make();
    EXPECT_EQ(routing.route(), (OutputRoute{monitor.id, monitor.name, true}));
    devices.add(spdif);
    ASSERT_EQ(moves.size(), 1u);
    EXPECT_EQ(moves.back(), (OutputRoute{spdif.id, spdif.name, false}));
}

TEST_F(Routing, ChoosingAnotherDeviceMovesTheOutputs)
{
    auto routing = make();
    chosen = headset.id;
    routing.refresh();
    ASSERT_EQ(moves.size(), 1u);
    EXPECT_EQ(moves.back(), (OutputRoute{headset.id, headset.name, false}));
    chosen.clear();
    routing.refresh();
    EXPECT_EQ(moves.back(), (OutputRoute{monitor.id, monitor.name, true}));
    routing.refresh();
    EXPECT_EQ(moves.size(), 2u);
}

TEST_F(Routing, EveryListChangeIsReported)
{
    int changes = 0;
    const AudioOutputRouting routing(devices, [this] { return chosen; }, [this](const OutputRoute &r) { moves.push_back(r); },
                                     [&] { ++changes; });
    devices.add(spdif);
    devices.makeDefault(headset.id);
    EXPECT_EQ(changes, 2);
    EXPECT_EQ(moves.size(), 1u);
}

TEST_F(Routing, NoCallbackAfterTheRoutingGoes)
{
    {
        auto routing = make();
    }
    EXPECT_FALSE(devices.changed);
    devices.makeDefault(headset.id);
    EXPECT_TRUE(moves.empty());
}

TEST(OutputDeviceChoices, ListsTheDefaultTheDevicesAndAMissingChoice)
{
    using Kind = OutputDeviceChoice::Kind;
    const std::vector<SystemOutputDevice> list{monitor, headset};
    const std::vector<OutputDeviceChoice> connected{{Kind::SystemDefault, "", ""},
                                                    {Kind::Device, monitor.id, monitor.name},
                                                    {Kind::Device, headset.id, headset.name}};
    EXPECT_EQ(outputDeviceChoices(list, "", ""), connected);
    EXPECT_EQ(outputDeviceChoices(list, headset.id, headset.name), connected);
    auto missing = connected;
    missing.push_back({Kind::Missing, spdif.id, spdif.name});
    EXPECT_EQ(outputDeviceChoices(list, spdif.id, spdif.name), missing);
    missing.back().name = spdif.id;
    EXPECT_EQ(outputDeviceChoices(list, spdif.id, ""), missing);
    EXPECT_EQ(outputDeviceChoices({}, "", ""), (std::vector<OutputDeviceChoice>{{Kind::SystemDefault, "", ""}}));
}

namespace {

class BlockedLister {
public:
    std::latch release{1};
    std::atomic<int> listings{0};

    std::vector<SystemOutputDevice> list()
    {
        ++listings;
        release.wait();
        return {monitor, headset};
    }
};

struct InBackground : ::testing::Test {
    std::shared_ptr<BlockedLister> lister = std::make_shared<BlockedLister>();
    FakeDevices *inner = nullptr;
    std::vector<std::thread> threads;
    std::mutex mutex;
    std::vector<std::function<void()>> posted;
    int changes = 0;

    FirstListingInBackground make()
    {
        auto devices = std::make_unique<FakeDevices>();
        devices->list = {monitor, headset};
        inner = devices.get();
        return FirstListingInBackground(
            std::move(devices), [lister = lister] { return lister->list(); },
            [this](std::function<void()> work) { threads.emplace_back(std::move(work)); },
            [this](std::function<void()> task) {
                std::lock_guard lock(mutex);
                posted.push_back(std::move(task));
            });
    }
    void runPosted()
    {
        std::vector<std::function<void()>> tasks;
        {
            std::lock_guard lock(mutex);
            tasks.swap(posted);
        }
        for (auto &task : tasks)
            task();
    }
    void finishListing()
    {
        if (!lister->release.try_wait())
            lister->release.count_down();
        for (auto &t : threads)
            t.join();
        threads.clear();
    }
    void TearDown() override { finishListing(); }
};

}

TEST_F(InBackground, TheFirstListingNeverBlocksTheCaller)
{
    auto devices = make();
    devices.setChangedCallback([this] { ++changes; });
    EXPECT_TRUE(devices.outputs().empty());
    EXPECT_FALSE(devices.listed());
    EXPECT_TRUE(devices.outputs().empty());
    EXPECT_EQ(threads.size(), 1u) << "one first listing however often it is asked";
    EXPECT_FALSE(inner->changed) << "the inner port is watched only once it has listed";
    finishListing();
    EXPECT_FALSE(devices.listed()) << "the result arrives on the owner's thread";
    runPosted();
    EXPECT_TRUE(devices.listed());
    EXPECT_EQ(changes, 1);
    EXPECT_EQ(devices.outputs(), (std::vector<SystemOutputDevice>{monitor, headset}));
    ASSERT_TRUE(inner->changed);
    inner->list = {headset};
    inner->changed();
    EXPECT_EQ(changes, 2);
    EXPECT_EQ(devices.outputs(), (std::vector<SystemOutputDevice>{headset}));
}

TEST_F(InBackground, RoutingFollowsTheDefaultUntilTheListingArrives)
{
    auto devices = make();
    std::vector<OutputRoute> moves;
    const AudioOutputRouting routing(devices, [] { return std::string(); },
                                     [&](const OutputRoute &r) { moves.push_back(r); });
    EXPECT_EQ(routing.route(), OutputRoute{});
    finishListing();
    runPosted();
    EXPECT_EQ(routing.route(), (OutputRoute{monitor.id, monitor.name, true}));
    EXPECT_EQ(moves.size(), 1u);
}

TEST_F(InBackground, AListingThatOutlivesItsOwnerPostsNothing)
{
    {
        auto devices = make();
        devices.setChangedCallback([this] { ++changes; });
        EXPECT_TRUE(devices.outputs().empty());
        while (lister->listings == 0)
            std::this_thread::yield();
    }
    finishListing();
    EXPECT_TRUE(posted.empty());
    EXPECT_EQ(changes, 0);
}
