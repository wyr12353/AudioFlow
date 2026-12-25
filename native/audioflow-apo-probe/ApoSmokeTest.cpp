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

struct SharedDspOptions {
    uint32_t limiterEnabled;
    uint32_t crossfeedMode;
    uint32_t channelMode;
    uint32_t loudnessEnabled;
    double balanceDb;
    double loudnessStrength;
    double loudnessRefVolume;
    double currentVolume;
};

struct SharedEqData {
    uint32_t enabled;
    uint32_t dualChannel;
    uint32_t reserved[2];
    double globalGainDb;
    SharedBand left[32];
    SharedBand right[32];
    SharedDspOptions options;
};

struct SharedEqSnapshot {
    uint32_t magic;
    uint32_t version;
    uint64_t generation;
    SharedEqData data;
};

static_assert(sizeof(SharedBand) == 32);
static_assert(sizeof(SharedDspOptions) == 48);
static_assert(sizeof(SharedEqData) == 2120);
static_assert(sizeof(SharedEqSnapshot) == 2136);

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
        CreateDirectoryW(stateRoot.c_str(), nullptr);
        CreateDirectoryW(apoRoot.c_str(), nullptr);
        CreateDirectoryW(snapshotsRoot.c_str(), nullptr);
        path_ = snapshotsRoot +
                L"\\aaaaaaaabbbbccccddddeeeeeeeeeeee.bin";
        snapshot_.magic = 0x51454641;
        snapshot_.version = 4;
        snapshot_.generation = 1;
        snapshot_.data.enabled = 1;
        snapshot_.data.dualChannel = 1;
        snapshot_.data.globalGainDb = 0.0;
        snapshot_.data.left[31] = {0, 1, 1000.0, 0.0, 1.41};
        snapshot_.data.right[31] = snapshot_.data.left[31];
        valid_ = write();
    }

    ~SharedConfigTestMapping() {
        DeleteFileW(path_.c_str());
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
    const double inputRms = calculateRms(buffer, frameCount / 2, channels);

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
        size_t processedFrames = 0;
        auto processBlock = [&](size_t startFrame) {
            APO_CONNECTION_PROPERTY inputProperty{};
            inputProperty.pBuffer = reinterpret_cast<UINT_PTR>(
                buffer.data() + startFrame * channels);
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
            return outputProperty.u32BufferFlags == BUFFER_VALID;
        };

        while (processedFrames < blockFrames) {
            success = success && processBlock(processedFrames);
            processedFrames += blockFrames;
        }
        if (expectedGainDb != 0.0) {
            mapping.publishGain(expectedGainDb);
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
        }
        while (processedFrames < frameCount) {
            success = success && processBlock(processedFrames);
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
            20.0 * std::log10(outputRms / inputRms);
        const double tolerance = expectedGainDb == 0.0 ? 0.001 : 0.2;
        if (!success || maxAdjacentDelta > 0.06 ||
            std::abs(measuredGainDb - expectedGainDb) > tolerance) {
            ::fwprintf(
                stderr,
                L"Unexpected processing result: expected %.3f dB, measured %.3f dB\n",
                expectedGainDb,
                measuredGainDb);
            success = false;
        } else {
            ::wprintf(
                L"AudioFlow APO COM and processing test passed: %.3f dB.\n",
                measuredGainDb);
        }
        configuration->UnlockForProcess();
    }

    mediaType->Release();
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
