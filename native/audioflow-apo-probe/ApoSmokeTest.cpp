#define NOMINMAX
#define WIN32_LEAN_AND_MEAN

#include <windows.h>

#include <initguid.h>
#include <audioenginebaseapo.h>
#include <audiomediatype.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <string>
#include <thread>
#include <vector>

namespace {

constexpr GUID kAudioFlowApoClsid{
    0x92d74466,
    0x9ce1,
    0x4a7d,
    {0xa0, 0x5a, 0x40, 0x73, 0x2c, 0xb1, 0x89, 0x8f}};

constexpr wchar_t kTestEndpointGuid[] =
    L"{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}";

struct SharedBand {
    uint32_t filterType;
    uint32_t enabled;
    double frequencyHz;
    double gainDb;
    double q;
};

constexpr uint32_t kProtocolMagic = 0x51454641;
constexpr uint32_t kProtocolVersion = 5;
constexpr size_t kMaxBands = 32;

struct SharedDspOptions {
    uint32_t limiterEnabled;
    uint32_t crossfeedMode;
    uint32_t channelMode;
    uint32_t loudnessEnabled;
    double balanceDb;
    double loudnessStrength;
    double loudnessRefVolume;
    double currentVolume;
    uint32_t convolverEnabled;
    uint32_t convolverReserved;
    double convolverMix;
    double convolverGainDb;
    uint64_t convolverIrHash;
};

struct SharedEqData {
    uint32_t enabled;
    uint32_t dualChannel;
    uint32_t reserved[2];
    double globalGainDb;
    SharedBand left[kMaxBands];
    SharedBand right[kMaxBands];
    SharedDspOptions options;
};

struct SharedEqSnapshot {
    uint32_t magic;
    uint32_t version;
    uint64_t generation;
    SharedEqData data;
};

static_assert(sizeof(SharedBand) == 32);
static_assert(sizeof(SharedDspOptions) == 80);
static_assert(sizeof(SharedEqData) == 2152);
static_assert(sizeof(SharedEqSnapshot) == 2168);

uint64_t fnv1aBytesU64(const uint8_t *bytes, size_t length) {
    uint64_t hash = 0xcbf29ce484222325ULL;
    for (size_t index = 0; index < length; ++index) {
        hash ^= static_cast<uint64_t>(bytes[index]);
        hash *= 0x100000001b3ULL;
    }
    return hash == 0 ? 1ULL : hash;
}

std::vector<uint8_t> encodeWavF32(
    uint32_t sampleRate,
    uint16_t channels,
    const std::vector<float> &interleaved) {
    const uint32_t dataBytes =
        static_cast<uint32_t>(interleaved.size() * sizeof(float));
    const uint32_t blockAlign =
        static_cast<uint32_t>(channels) * sizeof(float);
    std::vector<uint8_t> out;
    out.reserve(44 + dataBytes);
    auto appendU16 = [&](uint16_t value) {
        out.push_back(static_cast<uint8_t>(value & 0xff));
        out.push_back(static_cast<uint8_t>((value >> 8) & 0xff));
    };
    auto appendU32 = [&](uint32_t value) {
        for (int shift = 0; shift < 32; shift += 8) {
            out.push_back(static_cast<uint8_t>((value >> shift) & 0xff));
        }
    };
    out.insert(out.end(), {'R', 'I', 'F', 'F'});
    appendU32(36U + dataBytes);
    out.insert(out.end(), {'W', 'A', 'V', 'E'});
    out.insert(out.end(), {'f', 'm', 't', ' '});
    appendU32(16U);
    appendU16(3U); // IEEE float
    appendU16(channels);
    appendU32(sampleRate);
    appendU32(sampleRate * blockAlign);
    appendU16(static_cast<uint16_t>(blockAlign));
    appendU16(32U);
    out.insert(out.end(), {'d', 'a', 't', 'a'});
    appendU32(dataBytes);
    const auto *bytes = reinterpret_cast<const uint8_t *>(interleaved.data());
    out.insert(out.end(), bytes, bytes + dataBytes);
    return out;
}

class FakeEndpointProperties final : public IPropertyStore {
public:
    STDMETHODIMP QueryInterface(REFIID interfaceId, void **interfaceOut) override {
        if (interfaceOut == nullptr) {
            return E_POINTER;
        }
        if (interfaceId == IID_IUnknown || interfaceId == IID_IPropertyStore) {
            *interfaceOut = static_cast<IPropertyStore *>(this);
            AddRef();
            return S_OK;
        }
        *interfaceOut = nullptr;
        return E_NOINTERFACE;
    }

    STDMETHODIMP_(ULONG) AddRef() override {
        return ++refCount;
    }

    STDMETHODIMP_(ULONG) Release() override {
        return --refCount;
    }

    STDMETHODIMP GetCount(DWORD *count) override {
        if (count == nullptr) {
            return E_POINTER;
        }
        *count = 1;
        return S_OK;
    }

    STDMETHODIMP GetAt(DWORD, PROPERTYKEY *) override {
        return E_NOTIMPL;
    }

    STDMETHODIMP GetValue(
        REFPROPERTYKEY key,
        PROPVARIANT *value) override {
        if (value == nullptr) {
            return E_POINTER;
        }
        PropVariantInit(value);
        if (key.fmtid != PKEY_AudioEndpoint_GUID.fmtid ||
            key.pid != PKEY_AudioEndpoint_GUID.pid) {
            return E_NOTFOUND;
        }
        const size_t bytes = sizeof(kTestEndpointGuid);
        auto *text = static_cast<wchar_t *>(CoTaskMemAlloc(bytes));
        if (text == nullptr) {
            return E_OUTOFMEMORY;
        }
        std::memcpy(text, kTestEndpointGuid, bytes);
        value->vt = VT_LPWSTR;
        value->pwszVal = text;
        return S_OK;
    }

    STDMETHODIMP SetValue(REFPROPERTYKEY, REFPROPVARIANT) override {
        return E_NOTIMPL;
    }

    STDMETHODIMP Commit() override {
        return E_NOTIMPL;
    }

private:
    ULONG refCount = 1;
};

class SharedConfigTestMapping {
public:
    SharedConfigTestMapping() {
        wchar_t publicRoot[32768]{};
        const DWORD length = GetEnvironmentVariableW(
            L"PUBLIC",
            publicRoot,
            static_cast<DWORD>(std::size(publicRoot)));
        if (length == 0 || length >= std::size(publicRoot)) {
            wcscpy_s(
                publicRoot,
                std::size(publicRoot),
                L"C:\\Users\\Public");
        }
        const std::wstring stateRoot =
            std::wstring(publicRoot) + L"\\Documents\\AudioFlow";
        const std::wstring apoRoot = stateRoot + L"\\Apo";
        const std::wstring snapshotsRoot = apoRoot + L"\\snapshots";
        const std::wstring irsRoot = apoRoot + L"\\irs";
        CreateDirectoryW(stateRoot.c_str(), nullptr);
        CreateDirectoryW(apoRoot.c_str(), nullptr);
        CreateDirectoryW(snapshotsRoot.c_str(), nullptr);
        CreateDirectoryW(irsRoot.c_str(), nullptr);
        path_ = snapshotsRoot +
                L"\\aaaaaaaabbbbccccddddeeeeeeeeeeee.bin";
        irPath_ = irsRoot +
                  L"\\aaaaaaaabbbbccccddddeeeeeeeeeeee.wav";
        snapshot_.magic = kProtocolMagic;
        snapshot_.version = kProtocolVersion;
        snapshot_.generation = 1;
        snapshot_.data.enabled = 1;
        snapshot_.data.dualChannel = 1;
        snapshot_.data.globalGainDb = 0.0;
        snapshot_.data.options.convolverMix = 1.0;
        snapshot_.data.left[31] = {0, 1, 1000.0, 0.0, 1.41};
        snapshot_.data.right[31] = snapshot_.data.left[31];
        valid_ = write();
    }

    ~SharedConfigTestMapping() {
        DeleteFileW(path_.c_str());
        DeleteFileW(irPath_.c_str());
    }

    bool valid() const {
        return valid_;
    }

    void publishGain(double gainDb) {
        snapshot_.data.left[31].gainDb = gainDb;
        snapshot_.data.right[31].gainDb = gainDb;
        ++snapshot_.generation;
        valid_ = write() && valid_;
    }

    bool enableConvolver(const std::vector<uint8_t> &irBytes) {
        HANDLE file = CreateFileW(
            irPath_.c_str(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            nullptr);
        if (file == INVALID_HANDLE_VALUE) {
            return false;
        }
        DWORD written = 0;
        const BOOL success = WriteFile(
            file,
            irBytes.data(),
            static_cast<DWORD>(irBytes.size()),
            &written,
            nullptr);
        CloseHandle(file);
        if (!success || written != irBytes.size()) {
            return false;
        }
        snapshot_.data.left[31].enabled = 0;
        snapshot_.data.right[31].enabled = 0;
        snapshot_.data.options.convolverEnabled = 1;
        snapshot_.data.options.convolverReserved = 0;
        snapshot_.data.options.convolverMix = 1.0;
        snapshot_.data.options.convolverGainDb = 0.0;
        snapshot_.data.options.convolverIrHash =
            fnv1aBytesU64(irBytes.data(), irBytes.size());
        ++snapshot_.generation;
        valid_ = write() && valid_;
        return valid_;
    }

private:
    bool write() {
        HANDLE file = CreateFileW(
            path_.c_str(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            nullptr);
        if (file == INVALID_HANDLE_VALUE) {
            return false;
        }
        DWORD written = 0;
        const BOOL success = WriteFile(
            file,
            &snapshot_,
            sizeof(snapshot_),
            &written,
            nullptr);
        CloseHandle(file);
        return success && written == sizeof(snapshot_);
    }

    std::wstring path_;
    std::wstring irPath_;
    SharedEqSnapshot snapshot_{};
    bool valid_ = false;
};

bool succeeded(HRESULT result, const wchar_t *operation) {
    if (SUCCEEDED(result)) {
        return true;
    }
    ::fwprintf(stderr, L"%ls failed: 0x%08lx\n", operation, result);
    return false;
}

double calculateRms(
    const std::vector<float> &samples,
    size_t start,
    size_t channels) {
    double energy = 0.0;
    size_t count = 0;
    for (size_t index = start; index < samples.size(); index += channels) {
        energy += static_cast<double>(samples[index]) *
                  static_cast<double>(samples[index]);
        ++count;
    }
    return count == 0 ? 0.0 : std::sqrt(energy / static_cast<double>(count));
}

class SimpleOuterUnknown final : public IUnknown {
public:
    STDMETHODIMP QueryInterface(REFIID interfaceId, void **interfaceOut) override {
        if (interfaceId != IID_IUnknown) {
            if (interfaceOut != nullptr) {
                *interfaceOut = nullptr;
            }
            return E_NOINTERFACE;
        }
        if (interfaceOut == nullptr) {
            return E_POINTER;
        }
        *interfaceOut = static_cast<IUnknown *>(this);
        AddRef();
        return S_OK;
    }

    STDMETHODIMP_(ULONG) AddRef() override {
        return ++refCount;
    }

    STDMETHODIMP_(ULONG) Release() override {
        return --refCount;
    }

private:
    ULONG refCount = 1;
};

bool verifyAggregation(IClassFactory *factory) {
    SimpleOuterUnknown outer;
    IUnknown *innerUnknown = nullptr;
    const HRESULT result = factory->CreateInstance(
        &outer,
        IID_IUnknown,
        reinterpret_cast<void **>(&innerUnknown));
    if (FAILED(result) || innerUnknown == nullptr) {
        ::fwprintf(
            stderr,
            L"Aggregated CreateInstance failed: 0x%08lx\n",
            result);
        return false;
    }
    innerUnknown->Release();
    return true;
}

bool verifyProcessing(
    IAudioProcessingObject *apo,
    IAudioProcessingObjectRT *realTime,
    IAudioProcessingObjectConfiguration *configuration,
    double expectedGainDb) {
    SharedConfigTestMapping mapping;
    if (!mapping.valid()) {
        ::fwprintf(stderr, L"Unable to create shared APO configuration mapping.\n");
        return false;
    }
    // Publish the expected gain into the v5 shared snapshot before locking so the
    // APO's shared-config path (not the compile-time probe fallback) is exercised.
    mapping.publishGain(expectedGainDb);
    if (!mapping.valid()) {
        ::fwprintf(stderr, L"Unable to publish shared APO configuration.\n");
        return false;
    }
    FakeEndpointProperties endpointProperties;
    APOInitSystemEffects initialization{};
    initialization.APOInit.cbSize = sizeof(initialization);
    initialization.APOInit.clsid = kAudioFlowApoClsid;
    initialization.pAPOEndpointProperties = &endpointProperties;
    if (!succeeded(
            apo->Initialize(
                sizeof(initialization),
                reinterpret_cast<BYTE *>(&initialization)),
            L"APO Initialize")) {
        return false;
    }

    constexpr DWORD framesPerSecond = 48'000;
    constexpr DWORD channels = 2;
    constexpr size_t frameCount = framesPerSecond;
    UNCOMPRESSEDAUDIOFORMAT format{};
    format.guidFormatType = KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    format.dwSamplesPerFrame = channels;
    format.dwBytesPerSampleContainer = sizeof(float);
    format.dwValidBitsPerSample = 32;
    format.fFramesPerSecond = static_cast<float>(framesPerSecond);
    format.dwChannelMask = 3;

    IAudioMediaType *mediaType = nullptr;
    if (!succeeded(
            CreateAudioMediaTypeFromUncompressedAudioFormat(
                &format,
                &mediaType),
            L"CreateAudioMediaTypeFromUncompressedAudioFormat")) {
        return false;
    }

    std::vector<float> buffer(frameCount * channels);
    auto fillInput = [&]() {
        for (size_t frame = 0; frame < frameCount; ++frame) {
            const double phase =
                2.0 * 3.14159265358979323846 * 1'000.0 *
                static_cast<double>(frame) /
                static_cast<double>(framesPerSecond);
            const float sample =
                static_cast<float>(std::sin(phase) * 0.1);
            buffer[frame * channels] = sample;
            buffer[frame * channels + 1] = sample;
        }
    };
    fillInput();

    APO_CONNECTION_DESCRIPTOR inputDescriptor{};
    inputDescriptor.Type = APO_CONNECTION_BUFFER_TYPE_ALLOCATED;
    inputDescriptor.pBuffer = reinterpret_cast<UINT_PTR>(buffer.data());
    inputDescriptor.u32MaxFrameCount = frameCount;
    inputDescriptor.pFormat = mediaType;
    inputDescriptor.u32Signature = APO_CONNECTION_DESCRIPTOR_SIGNATURE;
    APO_CONNECTION_DESCRIPTOR outputDescriptor = inputDescriptor;
    APO_CONNECTION_DESCRIPTOR *inputs[] = {&inputDescriptor};
    APO_CONNECTION_DESCRIPTOR *outputs[] = {&outputDescriptor};

    bool success = succeeded(
        configuration->LockForProcess(1, inputs, 1, outputs),
        L"LockForProcess");
    if (success) {
        constexpr size_t blockFrames = 480;
        auto runPhase = [&](double targetGainDb, const wchar_t *phaseLabel) -> bool {
            fillInput();
            const double inputRms =
                calculateRms(buffer, frameCount / 2, channels);
            size_t processedFrames = 0;
            bool phaseSuccess = true;
            while (processedFrames < frameCount) {
                APO_CONNECTION_PROPERTY inputProperty{};
                inputProperty.pBuffer = reinterpret_cast<UINT_PTR>(
                    buffer.data() + processedFrames * channels);
                inputProperty.u32ValidFrameCount = blockFrames;
                inputProperty.u32BufferFlags = BUFFER_VALID;
                inputProperty.u32Signature = APO_CONNECTION_PROPERTY_SIGNATURE;
                APO_CONNECTION_PROPERTY outputProperty = inputProperty;
                APO_CONNECTION_PROPERTY *inputProperties[] = {&inputProperty};
                APO_CONNECTION_PROPERTY *outputProperties[] = {&outputProperty};

                realTime->APOProcess(
                    1,
                    inputProperties,
                    1,
                    outputProperties);
                phaseSuccess = phaseSuccess &&
                    outputProperty.u32BufferFlags == BUFFER_VALID;
                processedFrames += blockFrames;
            }

            const double outputRms =
                calculateRms(buffer, frameCount / 2, channels);
            double maxAdjacentDelta = 0.0;
            for (size_t frame = 1; frame < frameCount; ++frame) {
                for (DWORD channel = 0; channel < channels; ++channel) {
                    const size_t index = frame * channels + channel;
                    maxAdjacentDelta = std::max(
                        maxAdjacentDelta,
                        std::abs(
                            static_cast<double>(buffer[index]) -
                            static_cast<double>(buffer[index - channels])));
                }
            }
            const double measuredGainDb =
                outputRms > 0.0 && inputRms > 0.0
                    ? 20.0 * std::log10(outputRms / inputRms)
                    : -1000.0;
            const double tolerance = targetGainDb == 0.0 ? 0.001 : 0.2;
            if (!phaseSuccess || maxAdjacentDelta > 0.06 ||
                std::abs(measuredGainDb - targetGainDb) > tolerance) {
                ::fwprintf(
                    stderr,
                    L"Unexpected processing result (%ls): expected %.3f dB, measured %.3f dB\n",
                    phaseLabel,
                    targetGainDb,
                    measuredGainDb);
                return false;
            }
            ::wprintf(
                L"AudioFlow APO processing phase passed (%ls): expected %.3f dB, measured %.3f dB.\n",
                phaseLabel,
                targetGainDb,
                measuredGainDb);
            return true;
        };

        success = runPhase(expectedGainDb, L"shared snapshot initial gain");
        if (success) {
            // Publish a gain different from the compile-time probe fallback so a
            // pass-through build (0 dB) and a +6 dB build both prove that the APO
            // actually read and applied the shared snapshot rather than falling
            // back to AUDIOFLOW_APO_PROBE_GAIN_DB.
            const double alternateGainDb =
                expectedGainDb == 0.0 ? -6.0 : 0.0;
            mapping.publishGain(alternateGainDb);
            if (!mapping.valid()) {
                ::fwprintf(
                    stderr,
                    L"Unable to publish alternate shared APO configuration.\n");
                success = false;
            } else {
                // Poll until ControlLoop picks up the published snapshot (avoids
                // flaking on loaded systems where 250ms is too short).
                const auto deadline =
                    std::chrono::steady_clock::now() + std::chrono::milliseconds(1500);
                do {
                    std::this_thread::sleep_for(std::chrono::milliseconds(50));
                    success = runPhase(
                        alternateGainDb,
                        L"shared snapshot override");
                } while (!success && std::chrono::steady_clock::now() < deadline);
            }
        }
        configuration->UnlockForProcess();
    }

    mediaType->Release();
    return success;
}

bool verifySilentTail(IClassFactory *factory) {
    if (factory == nullptr) {
        return false;
    }
    SharedConfigTestMapping mapping;
    if (!mapping.valid()) {
        ::fwprintf(stderr, L"Unable to create shared APO configuration mapping.\n");
        return false;
    }

    constexpr uint32_t framesPerSecond = 48'000;
    constexpr DWORD channels = 2;
    constexpr size_t blockFrames = 480;
    constexpr size_t irFrames = 4096;
    constexpr double decayTau = 600.0;
    std::vector<float> irSamples(irFrames * channels, 0.0f);
    for (size_t frame = 0; frame < irFrames; ++frame) {
        const float sample = static_cast<float>(
            0.5 * std::exp(-static_cast<double>(frame) / decayTau));
        irSamples[frame * channels] = sample;
        irSamples[frame * channels + 1] = sample;
    }
    const std::vector<uint8_t> irBytes =
        encodeWavF32(framesPerSecond, channels, irSamples);
    if (!mapping.enableConvolver(irBytes)) {
        ::fwprintf(stderr, L"Unable to publish convolver IR for silent tail test.\n");
        return false;
    }

    IAudioProcessingObject *apo = nullptr;
    IAudioProcessingObjectRT *realTime = nullptr;
    IAudioProcessingObjectConfiguration *configuration = nullptr;
    auto releaseAll = [&]() {
        if (configuration != nullptr) {
            configuration->Release();
            configuration = nullptr;
        }
        if (realTime != nullptr) {
            realTime->Release();
            realTime = nullptr;
        }
        if (apo != nullptr) {
            apo->Release();
            apo = nullptr;
        }
    };

    bool success = succeeded(
        factory->CreateInstance(
            nullptr,
            __uuidof(IAudioProcessingObject),
            reinterpret_cast<void **>(&apo)),
        L"Silent tail CreateInstance");
    if (success) {
        success = succeeded(
                      apo->QueryInterface(
                          __uuidof(IAudioProcessingObjectRT),
                          reinterpret_cast<void **>(&realTime)),
                      L"Silent tail QueryInterface RT") &&
                  succeeded(
                      apo->QueryInterface(
                          __uuidof(IAudioProcessingObjectConfiguration),
                          reinterpret_cast<void **>(&configuration)),
                      L"Silent tail QueryInterface Configuration");
    }

    FakeEndpointProperties endpointProperties;
    if (success) {
        APOInitSystemEffects initialization{};
        initialization.APOInit.cbSize = sizeof(initialization);
        initialization.APOInit.clsid = kAudioFlowApoClsid;
        initialization.pAPOEndpointProperties = &endpointProperties;
        success = succeeded(
            apo->Initialize(
                sizeof(initialization),
                reinterpret_cast<BYTE *>(&initialization)),
            L"Silent tail Initialize");
    }

    UNCOMPRESSEDAUDIOFORMAT format{};
    format.guidFormatType = KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    format.dwSamplesPerFrame = channels;
    format.dwBytesPerSampleContainer = sizeof(float);
    format.dwValidBitsPerSample = 32;
    format.fFramesPerSecond = static_cast<float>(framesPerSecond);
    format.dwChannelMask = 3;

    IAudioMediaType *mediaType = nullptr;
    if (success) {
        success = succeeded(
            CreateAudioMediaTypeFromUncompressedAudioFormat(
                &format,
                &mediaType),
            L"Silent tail CreateAudioMediaType");
    }

    std::vector<float> input(blockFrames * channels, 0.0f);
    std::vector<float> output(blockFrames * channels, 0.0f);
    input[0] = 0.1f;
    input[1] = 0.1f;

    bool locked = false;
    if (success) {
        APO_CONNECTION_DESCRIPTOR inputDescriptor{};
        inputDescriptor.Type = APO_CONNECTION_BUFFER_TYPE_ALLOCATED;
        inputDescriptor.pBuffer = reinterpret_cast<UINT_PTR>(input.data());
        inputDescriptor.u32MaxFrameCount = blockFrames;
        inputDescriptor.pFormat = mediaType;
        inputDescriptor.u32Signature = APO_CONNECTION_DESCRIPTOR_SIGNATURE;
        APO_CONNECTION_DESCRIPTOR outputDescriptor = inputDescriptor;
        outputDescriptor.pBuffer = reinterpret_cast<UINT_PTR>(output.data());
        APO_CONNECTION_DESCRIPTOR *inputs[] = {&inputDescriptor};
        APO_CONNECTION_DESCRIPTOR *outputs[] = {&outputDescriptor};
        success = succeeded(
            configuration->LockForProcess(1, inputs, 1, outputs),
            L"Silent tail LockForProcess");
        locked = success;
    }

    auto process = [&](APO_BUFFER_FLAGS inputFlags,
                       UINT32 inputFrames,
                       UINT_PTR inputBuffer,
                       APO_BUFFER_FLAGS outputFlags,
                       UINT32 outputFrames,
                       UINT_PTR outputBuffer,
                       APO_CONNECTION_PROPERTY *result) {
        APO_CONNECTION_PROPERTY inputProperty{};
        inputProperty.pBuffer = inputBuffer;
        inputProperty.u32ValidFrameCount = inputFrames;
        inputProperty.u32BufferFlags = inputFlags;
        inputProperty.u32Signature = APO_CONNECTION_PROPERTY_SIGNATURE;
        APO_CONNECTION_PROPERTY outputProperty{};
        outputProperty.pBuffer = outputBuffer;
        outputProperty.u32ValidFrameCount = outputFrames;
        outputProperty.u32BufferFlags = outputFlags;
        outputProperty.u32Signature = APO_CONNECTION_PROPERTY_SIGNATURE;
        APO_CONNECTION_PROPERTY *inputProperties[] = {&inputProperty};
        APO_CONNECTION_PROPERTY *outputProperties[] = {&outputProperty};
        realTime->APOProcess(1, inputProperties, 1, outputProperties);
        *result = outputProperty;
    };

    auto fillSentinel = [&]() {
        std::fill(output.begin(), output.end(), 1234.0f);
    };
    auto hasSentinel = [&]() {
        return std::any_of(
            output.begin(),
            output.end(),
            [](float sample) { return sample == 1234.0f; });
    };
    auto allSentinel = [&]() {
        return std::all_of(
            output.begin(),
            output.end(),
            [](float sample) { return sample == 1234.0f; });
    };

    if (success) {
        fillSentinel();
        APO_CONNECTION_PROPERTY result{};
        process(
            BUFFER_VALID,
            blockFrames,
            reinterpret_cast<UINT_PTR>(input.data()),
            BUFFER_VALID,
            blockFrames,
            reinterpret_cast<UINT_PTR>(output.data()),
            &result);
        if (result.u32BufferFlags != BUFFER_VALID ||
            result.u32ValidFrameCount != blockFrames) {
            ::fwprintf(stderr, L"Silent tail: impulse block was not processed.\n");
            success = false;
        } else if (hasSentinel()) {
            ::fwprintf(stderr, L"Silent tail: impulse block did not overwrite output.\n");
            success = false;
        }
    }

    const double decayRatio = std::exp(-static_cast<double>(blockFrames) / decayTau);
    double previousFirstSample = 0.0;
    double previousRms = 0.0;
    if (success) {
        previousRms = calculateRms(output, 0, channels);
        previousFirstSample = static_cast<double>(output[0]);
        if (!(previousRms > 1e-5)) {
            ::fwprintf(stderr, L"Silent tail: impulse block output was silent.\n");
            success = false;
        }
    }

    for (size_t block = 0; success && block < 5; ++block) {
        fillSentinel();
        APO_CONNECTION_PROPERTY result{};
        process(
            BUFFER_SILENT,
            blockFrames,
            0,
            BUFFER_SILENT,
            blockFrames,
            reinterpret_cast<UINT_PTR>(output.data()),
            &result);
        const double rms = calculateRms(output, 0, channels);
        if (result.u32BufferFlags != BUFFER_VALID ||
            result.u32ValidFrameCount != blockFrames) {
            ::fwprintf(
                stderr,
                L"Silent tail: block %zu was not rendered as valid output.\n",
                block);
            success = false;
        } else if (hasSentinel()) {
            ::fwprintf(
                stderr,
                L"Silent tail: block %zu did not overwrite output buffer.\n",
                block);
            success = false;
        } else if (!(rms > 0.0) || !(rms < previousRms * 0.97)) {
            ::fwprintf(
                stderr,
                L"Silent tail: block %zu did not decay (rms %.9f, previous %.9f).\n",
                block,
                rms,
                previousRms);
            success = false;
        } else {
            const double firstSample = static_cast<double>(output[0]);
            if (block > 0 &&
                std::abs(firstSample - previousFirstSample * decayRatio) >
                    std::abs(previousFirstSample * decayRatio) * 0.1 + 1e-6) {
                ::fwprintf(
                    stderr,
                    L"Silent tail: block %zu first sample did not follow IR decay.\n",
                    block);
                success = false;
            }
            previousFirstSample = firstSample;
            previousRms = rms;
        }
    }

    if (success) {
        // Invalid output buffer: must keep BUFFER_SILENT and must not advance
        // or reset the DSP state.
        fillSentinel();
        APO_CONNECTION_PROPERTY result{};
        process(
            BUFFER_SILENT,
            blockFrames,
            0,
            BUFFER_SILENT,
            blockFrames,
            0,
            &result);
        if (result.u32BufferFlags != BUFFER_SILENT ||
            result.u32ValidFrameCount != blockFrames) {
            ::fwprintf(stderr, L"Silent tail: null output did not preserve BUFFER_SILENT.\n");
            success = false;
        }
    }

    if (success) {
        fillSentinel();
        APO_CONNECTION_PROPERTY result{};
        process(
            BUFFER_SILENT,
            blockFrames,
            0,
            BUFFER_SILENT,
            blockFrames,
            reinterpret_cast<UINT_PTR>(output.data()),
            &result);
        const double rms = calculateRms(output, 0, channels);
        const double firstSample = static_cast<double>(output[0]);
        if (result.u32BufferFlags != BUFFER_VALID ||
            result.u32ValidFrameCount != blockFrames ||
            !(rms > 0.0) ||
            std::abs(firstSample - previousFirstSample * decayRatio) >
                std::abs(previousFirstSample * decayRatio) * 0.1 + 1e-6) {
            ::fwprintf(
                stderr,
                L"Silent tail: null output advanced or reset DSP state.\n");
            success = false;
        } else {
            previousFirstSample = firstSample;
            previousRms = rms;
        }
    }

    if (success) {
        // Oversized silent frame count: cannot fit scratch/output, must keep
        // BUFFER_SILENT without advancing or resetting DSP state.
        fillSentinel();
        APO_CONNECTION_PROPERTY result{};
        process(
            BUFFER_SILENT,
            blockFrames * 2,
            0,
            BUFFER_SILENT,
            blockFrames * 2,
            reinterpret_cast<UINT_PTR>(output.data()),
            &result);
        if (result.u32BufferFlags != BUFFER_SILENT ||
            result.u32ValidFrameCount != blockFrames * 2 ||
            !allSentinel()) {
            ::fwprintf(stderr, L"Silent tail: oversized silent buffer was not rejected safely.\n");
            success = false;
        }
    }

    if (success) {
        fillSentinel();
        APO_CONNECTION_PROPERTY result{};
        process(
            BUFFER_SILENT,
            blockFrames,
            0,
            BUFFER_SILENT,
            blockFrames,
            reinterpret_cast<UINT_PTR>(output.data()),
            &result);
        const double rms = calculateRms(output, 0, channels);
        const double firstSample = static_cast<double>(output[0]);
        if (result.u32BufferFlags != BUFFER_VALID ||
            result.u32ValidFrameCount != blockFrames ||
            !(rms > 0.0) ||
            std::abs(firstSample - previousFirstSample * decayRatio) >
                std::abs(previousFirstSample * decayRatio) * 0.1 + 1e-6) {
            ::fwprintf(
                stderr,
                L"Silent tail: oversized buffer advanced or reset DSP state.\n");
            success = false;
        }
    }

    if (success) {
        fillSentinel();
        APO_CONNECTION_PROPERTY result{};
        process(
            BUFFER_INVALID,
            blockFrames,
            0,
            BUFFER_SILENT,
            blockFrames,
            reinterpret_cast<UINT_PTR>(output.data()),
            &result);
        if (result.u32BufferFlags != BUFFER_INVALID ||
            result.u32ValidFrameCount != 0) {
            ::fwprintf(stderr, L"Silent tail: BUFFER_INVALID handling regressed.\n");
            success = false;
        }
    }

    if (locked) {
        configuration->UnlockForProcess();
    }
    if (mediaType != nullptr) {
        mediaType->Release();
    }
    releaseAll();
    if (success) {
        ::wprintf(L"AudioFlow APO silent-tail convolution test passed.\n");
    }
    return success;
}

} // namespace

int wmain(int argumentCount, wchar_t **arguments) {
    if (argumentCount != 3) {
        ::fwprintf(
            stderr,
            L"Usage: ApoSmokeTest.exe <path-to-apo.dll> <expected-gain-db>\n");
        return 2;
    }
    const double expectedGainDb = _wtof(arguments[2]);

    if (!succeeded(
            CoInitializeEx(nullptr, COINIT_MULTITHREADED),
            L"CoInitializeEx")) {
        return 1;
    }

    HMODULE module = LoadLibraryW(arguments[1]);
    if (module == nullptr) {
        ::fwprintf(
            stderr,
            L"LoadLibraryW failed: %lu\n",
            static_cast<unsigned long>(GetLastError()));
        CoUninitialize();
        return 1;
    }

    int exitCode = 0;
    auto getClassObject = reinterpret_cast<LPFNGETCLASSOBJECT>(
        GetProcAddress(module, "DllGetClassObject"));
    IClassFactory *factory = nullptr;
    IAudioProcessingObject *apo = nullptr;
    IAudioProcessingObjectRT *realTime = nullptr;
    IAudioProcessingObjectConfiguration *configuration = nullptr;
    IAudioSystemEffects *systemEffects = nullptr;

    if (getClassObject == nullptr ||
        !succeeded(
            getClassObject(
                kAudioFlowApoClsid,
                IID_IClassFactory,
                reinterpret_cast<void **>(&factory)),
            L"DllGetClassObject")) {
        exitCode = 1;
    } else if (!succeeded(
                   factory->CreateInstance(
                       nullptr,
                       __uuidof(IAudioProcessingObject),
                       reinterpret_cast<void **>(&apo)),
                   L"IClassFactory::CreateInstance")) {
        exitCode = 1;
    } else if (!verifyAggregation(factory)) {
        exitCode = 1;
    } else if (!succeeded(
                   apo->QueryInterface(
                       __uuidof(IAudioProcessingObjectRT),
                       reinterpret_cast<void **>(&realTime)),
                   L"QueryInterface RT") ||
               !succeeded(
                   apo->QueryInterface(
                       __uuidof(IAudioProcessingObjectConfiguration),
                       reinterpret_cast<void **>(&configuration)),
                   L"QueryInterface Configuration") ||
               !succeeded(
                   apo->QueryInterface(
                       __uuidof(IAudioSystemEffects),
                       reinterpret_cast<void **>(&systemEffects)),
                   L"QueryInterface IAudioSystemEffects")) {
        exitCode = 1;
    } else if (!verifyProcessing(
                   apo,
                   realTime,
                   configuration,
                   expectedGainDb)) {
        exitCode = 1;
    } else if (!verifySilentTail(factory)) {
        exitCode = 1;
    }

    if (systemEffects != nullptr) {
        systemEffects->Release();
    }
    if (configuration != nullptr) {
        configuration->Release();
    }
    if (realTime != nullptr) {
        realTime->Release();
    }
    if (apo != nullptr) {
        apo->Release();
    }
    if (factory != nullptr) {
        factory->Release();
    }

    FreeLibrary(module);
    CoUninitialize();
    return exitCode;
}
