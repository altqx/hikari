#pragma once

#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::application {

struct SystemOutputDevice {
    // Stable across restarts and replugging.
    std::string id;
    std::string name;
    bool isDefault = false;

    friend bool operator==(const SystemOutputDevice &, const SystemOutputDevice &) = default;
};

// `changed` runs on the owner's thread when a device is added or removed or
// the default output changes.
class AudioDevicesPort {
public:
    virtual ~AudioDevicesPort() = default;
    virtual std::vector<SystemOutputDevice> outputs() const = 0;
    virtual void setChangedCallback(std::function<void()> changed) = 0;
    // False while the first listing is still under way; outputs() is empty until then.
    virtual bool listed() const { return true; }
};

class NoAudioDevices final : public AudioDevicesPort {
public:
    std::vector<SystemOutputDevice> outputs() const override { return {}; }
    void setChangedCallback(std::function<void()>) override {}
};

// Runs `firstList` once on `background`, so a platform listing that stalls (PulseAudio unreachable, #1717) never
// blocks the owner's thread. That listing can outlive this object, so `firstList` must not touch anything the owner
// owns, and `post` is never called once this object is gone. Until the listing is posted back, outputs() is empty;
// then the changed callback runs, and from then on `inner` is asked and watched on the owner's thread.
class FirstListingInBackground final : public AudioDevicesPort {
public:
    using List = std::function<std::vector<SystemOutputDevice>()>;
    using Run = std::function<void(std::function<void()>)>;
    FirstListingInBackground(std::unique_ptr<AudioDevicesPort> inner, List firstList, Run background, Run post);
    ~FirstListingInBackground() override;
    FirstListingInBackground(FirstListingInBackground &&) = default;
    std::vector<SystemOutputDevice> outputs() const override;
    void setChangedCallback(std::function<void()> changed) override;
    bool listed() const override { return m_state->listed; }

private:
    struct Gate {
        std::mutex mutex;
        bool open = true;
    };
    struct State {
        std::unique_ptr<AudioDevicesPort> inner;
        bool listed = false;
        std::function<void()> changed;
    };
    std::shared_ptr<State> m_state;
    std::shared_ptr<Gate> m_gate;
    List m_firstList;
    Run m_background;
    Run m_post;
    mutable bool m_started = false;
};

struct OutputRoute {
    std::string id;   // empty when no device is connected
    std::string name;
    // Also true while the chosen device is not connected.
    bool systemDefault = true;

    friend bool operator==(const OutputRoute &, const OutputRoute &) = default;
};

// The chosen device when connected, else the default (else the first), else
// none.
OutputRoute resolveOutputRoute(const std::vector<SystemOutputDevice> &devices, std::string_view chosenId);

// `moved` runs only when the route changes.
class AudioOutputRouting {
public:
    using Moved = std::function<void(const OutputRoute &)>;
    // `chosen` is read each time the route is resolved. `listChanged` runs after each change of the device list.
    AudioOutputRouting(AudioDevicesPort &devices, std::function<std::string()> chosen, Moved moved,
                       std::function<void()> listChanged = {});
    ~AudioOutputRouting();
    AudioOutputRouting(const AudioOutputRouting &) = delete;
    AudioOutputRouting &operator=(const AudioOutputRouting &) = delete;

    const OutputRoute &route() const { return m_route; }
    std::vector<SystemOutputDevice> devices() const { return m_devices.outputs(); }
    // Call after the setting changes.
    void refresh();

private:
    AudioDevicesPort &m_devices;
    std::function<std::string()> m_chosen;
    Moved m_moved;
    std::function<void()> m_listChanged;
    OutputRoute m_route;
};

struct OutputDeviceChoice {
    enum class Kind {
        SystemDefault, // stores an empty id
        Device,
        Missing,       // chosen but not connected
    };
    Kind kind = Kind::SystemDefault;
    std::string id;
    std::string name;

    friend bool operator==(const OutputDeviceChoice &, const OutputDeviceChoice &) = default;
};

// System default, the connected devices, then the chosen one when missing.
std::vector<OutputDeviceChoice> outputDeviceChoices(const std::vector<SystemOutputDevice> &devices,
                                                    std::string_view chosenId, std::string_view chosenName);

}
