#define NOMINMAX
#define WIN32_LEAN_AND_MEAN

#include <atlbase.h>
#include <atlcom.h>
#include <windows.h>

#include <initguid.h>
#include <audioenginebaseapo.h>
#include <audioengineextensionapo.h>
#include <baseaudioprocessingobject.h>

#include <atomic>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstring>
#include <cwchar>
#include <mutex>
#include <new>
#include <thread>
#include <vector>

#include "AudioFlowDsp.h"

#ifndef AUDIOFLOW_APO_PROBE_GAIN_DB
#define AUDIOFLOW_APO_PROBE_GAIN_DB 0.0
#endif

namespace {

constexpr GUID kAudioFlowApoClsid{
    0x92d74466,
    0x9ce1,
    0x4a7d,
    {0xa0, 0x5a, 0x40, 0x73, 0x2c, 0xb1, 0x89, 0x8f}};

constexpr uint32_t kProtocolMagic = 0x51454641;
constexpr uint32_t kProtocolVersion = 5;
constexpr size_t kMaxBands = 32;
constexpr size_t kMaxIrBytes = 8 * 1024 * 1024;
constexpr uint32_t kConvolverLatencyFrames = 256;
constexpr uintptr_t kBypassTokenValue = 1;

uint64_t Fnv1aBytesU64(const uint8_t *bytes, size_t length) {
    uint64_t hash = 0xcbf29ce484222325ULL;
    for (size_t index = 0; index < length; ++index) {
        hash ^= static_cast<uint64_t>(bytes[index]);
        hash *= 0x100000001b3ULL;
    }
    return hash == 0 ? 1ULL : hash;
}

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
static_assert(sizeof(APOInitSystemEffects3) <= 128);

std::atomic<LONG> g_activeObjects{0};
std::atomic<LONG> g_serverLocks{0};
HMODULE g_module{nullptr};
std::once_flag g_sharedSnapshotsDirectoryOnce;
wchar_t g_sharedSnapshotsDirectory[32768]{};
wchar_t g_sharedIrsDirectory[32768]{};

class AudioFlowModule : public ATL::CAtlDllModuleT<AudioFlowModule> {};
AudioFlowModule g_atlModule;

void AppendProbeLog(const wchar_t *event, long value) {
    HKEY key = nullptr;
    if (RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            L"SOFTWARE\\AudioFlow\\ApoProbe\\Runtime",
            0,
            KEY_SET_VALUE,
            &key) != ERROR_SUCCESS) {
        return;
    }
    const DWORD state = static_cast<DWORD>(value);
    RegSetValueExW(
        key,
        event,
        0,
        REG_DWORD,
        reinterpret_cast<const BYTE *>(&state),
        sizeof(state));
    RegCloseKey(key);
}

void CompactEndpointGuid(
    const wchar_t *endpointGuid,
    wchar_t compact[33]) {
    compact[0] = L'\0';
    if (endpointGuid == nullptr) {
        return;
    }
    size_t length = 0;
    for (size_t index = 0;
         endpointGuid[index] != L'\0' && length < 32;
         ++index) {
        wchar_t character = endpointGuid[index];
        if (character >= L'A' && character <= L'F') {
            character = static_cast<wchar_t>(character + (L'a' - L'A'));
        }
        if ((character >= L'0' && character <= L'9') ||
            (character >= L'a' && character <= L'f')) {
            compact[length++] = character;
        }
    }
    compact[length] = L'\0';
}

void SetEndpointRuntimeValue(
    const wchar_t *endpointGuid,
    const wchar_t *field,
    DWORD type,
    const void *value,
    DWORD valueSize) {
    wchar_t compact[33]{};
    CompactEndpointGuid(endpointGuid, compact);
    if (wcslen(compact) != 32) {
        return;
    }
    wchar_t valueName[96];
    if (swprintf_s(
            valueName,
            L"Endpoint.%ls.%ls",
            compact,
            field) < 0) {
        return;
    }
    HKEY key = nullptr;
    if (RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            L"SOFTWARE\\AudioFlow\\ApoProbe\\Runtime",
            0,
            KEY_SET_VALUE,
            &key) != ERROR_SUCCESS) {
        return;
    }
    RegSetValueExW(key, valueName, 0, type, static_cast<const BYTE *>(value), valueSize);
    RegCloseKey(key);
}

void WriteEndpointHeartbeat(const wchar_t *endpointGuid) {
    FILETIME fileTime{};
    GetSystemTimeAsFileTime(&fileTime);
    ULARGE_INTEGER ticks{};
    ticks.LowPart = fileTime.dwLowDateTime;
    ticks.HighPart = fileTime.dwHighDateTime;
    constexpr uint64_t windowsToUnixSeconds = 11'644'473'600ULL;
    const uint64_t unixSeconds =
        ticks.QuadPart / 10'000'000ULL - windowsToUnixSeconds;
    SetEndpointRuntimeValue(
        endpointGuid,
        L"Heartbeat",
        REG_QWORD,
        &unixSeconds,
        sizeof(unixSeconds));
}

void WriteEndpointChildState(const wchar_t *endpointGuid, bool ok) {
    const DWORD state = ok ? 1U : 0U;
    SetEndpointRuntimeValue(
        endpointGuid,
        L"ChildOk",
        REG_DWORD,
        &state,
        sizeof(state));
}

void WriteEndpointReady(const wchar_t *endpointGuid, bool ready) {
    const DWORD state = ready ? 1U : 0U;
    SetEndpointRuntimeValue(
        endpointGuid,
        L"EngineReady",
        REG_DWORD,
        &state,
        sizeof(state));
}

const wchar_t* SharedSnapshotsDirectory() {
    std::call_once(g_sharedSnapshotsDirectoryOnce, [] {
        wchar_t publicRoot[32768]{};
        const DWORD length = GetEnvironmentVariableW(
            L"PUBLIC",
            publicRoot,
            static_cast<DWORD>(std::size(publicRoot)));
        if (length == 0 || length >= std::size(publicRoot)) {
            StringCchCopyW(
                publicRoot,
                std::size(publicRoot),
                L"C:\\Users\\Public");
        }
        StringCchPrintfW(
            g_sharedSnapshotsDirectory,
            std::size(g_sharedSnapshotsDirectory),
            L"%ls\\Documents\\AudioFlow\\Apo\\snapshots",
            publicRoot);
        StringCchPrintfW(
            g_sharedIrsDirectory,
            std::size(g_sharedIrsDirectory),
            L"%ls\\Documents\\AudioFlow\\Apo\\irs",
            publicRoot);
    });
    return g_sharedSnapshotsDirectory;
}

bool TryReadEndpointIr(const wchar_t *endpointGuid, std::vector<uint8_t> *outBytes) {
    if (outBytes == nullptr) {
        return false;
    }
    outBytes->clear();
    wchar_t compact[33]{};
    CompactEndpointGuid(endpointGuid, compact);
    if (compact[0] == L'\0') {
        return false;
    }
    (void)SharedSnapshotsDirectory();
    wchar_t path[32768]{};
    if (FAILED(StringCchPrintfW(
            path,
            std::size(path),
            L"%ls\\%ls.wav",
            g_sharedIrsDirectory,
            compact))) {
        return false;
    }
    HANDLE file = CreateFileW(
        path,
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (file == INVALID_HANDLE_VALUE) {
        return false;
    }
    LARGE_INTEGER fileSize{};
    if (!GetFileSizeEx(file, &fileSize) || fileSize.QuadPart <= 44 ||
        static_cast<uint64_t>(fileSize.QuadPart) > kMaxIrBytes) {
        CloseHandle(file);
        return false;
    }
    const size_t total = static_cast<size_t>(fileSize.QuadPart);
    outBytes->resize(total);
    size_t offset = 0;
    while (offset < total) {
        DWORD chunk = static_cast<DWORD>(std::min<size_t>(total - offset, 65536U));
        DWORD readBytes = 0;
        if (!ReadFile(file, outBytes->data() + offset, chunk, &readBytes, nullptr) ||
            readBytes == 0) {
            CloseHandle(file);
            outBytes->clear();
            return false;
        }
        offset += readBytes;
    }
    CloseHandle(file);
    return true;
}

bool ReadEndpointGuid(
    IPropertyStore *endpointProperties,
    wchar_t *endpointGuid,
    size_t endpointGuidLength) {
    if (endpointProperties == nullptr || endpointGuid == nullptr ||
        endpointGuidLength == 0) {
        return false;
    }

    PROPVARIANT value;
    PropVariantInit(&value);
    const HRESULT result =
        endpointProperties->GetValue(PKEY_AudioEndpoint_GUID, &value);
    const bool success =
        SUCCEEDED(result) && value.vt == VT_LPWSTR && value.pwszVal != nullptr &&
        SUCCEEDED(StringCchCopyW(endpointGuid, endpointGuidLength, value.pwszVal));
    PropVariantClear(&value);
    return success;
}

bool ReadOriginalApoClsid(const wchar_t *endpointGuid, CLSID *originalClsid) {
    if (endpointGuid == nullptr || originalClsid == nullptr) {
        return false;
    }

    wchar_t keyPath[256];
    if (swprintf_s(
            keyPath,
            L"SOFTWARE\\AudioFlow\\ApoProbe\\Endpoints\\%ls",
            endpointGuid) < 0) {
        return false;
    }

    HKEY key = nullptr;
    if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, keyPath, 0, KEY_QUERY_VALUE, &key) !=
        ERROR_SUCCESS) {
        return false;
    }

    DWORD enableChild = 1;
    DWORD enableChildSize = sizeof(enableChild);
    const LSTATUS enableResult = RegGetValueW(
        key,
        nullptr,
        L"EnableOriginalChild",
        RRF_RT_REG_DWORD,
        nullptr,
        &enableChild,
        &enableChildSize);
    if (enableResult == ERROR_SUCCESS && enableChild == 0) {
        RegCloseKey(key);
        return false;
    }

    wchar_t clsidText[64];
    DWORD clsidSize = sizeof(clsidText);
    LSTATUS readResult = RegGetValueW(
        key,
        nullptr,
        L"OriginalClsid",
        RRF_RT_REG_SZ,
        nullptr,
        clsidText,
        &clsidSize);
    if (readResult != ERROR_SUCCESS) {
        clsidSize = sizeof(clsidText);
        readResult = RegGetValueW(
            key,
            nullptr,
            L"OriginalMfxClsid",
            RRF_RT_REG_SZ,
            nullptr,
            clsidText,
            &clsidSize);
    }
    RegCloseKey(key);

    return readResult == ERROR_SUCCESS &&
           SUCCEEDED(CLSIDFromString(clsidText, originalClsid)) &&
           *originalClsid != kAudioFlowApoClsid;
}

bool TryReadSharedConfig(
    const wchar_t *endpointGuid,
    SharedEqData *data,
    uint64_t *generation,
    DWORD *errorOut = nullptr) {
    if (endpointGuid == nullptr || data == nullptr || generation == nullptr) {
        return false;
    }
    wchar_t compact[33]{};
    CompactEndpointGuid(endpointGuid, compact);
    if (wcslen(compact) != 32) {
        if (errorOut != nullptr) {
            *errorOut = ERROR_INVALID_PARAMETER;
        }
        return false;
    }
    wchar_t path[32768];
    if (swprintf_s(
            path,
            L"%ls\\%ls.bin",
            SharedSnapshotsDirectory(),
            compact) < 0) {
        if (errorOut != nullptr) {
            *errorOut = ERROR_BUFFER_OVERFLOW;
        }
        return false;
    }
    HANDLE file = CreateFileW(
        path,
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (file == INVALID_HANDLE_VALUE) {
        if (errorOut != nullptr) {
            *errorOut = GetLastError();
        }
        return false;
    }
    SharedEqSnapshot snapshot{};
    DWORD bytesRead = 0;
    const BOOL readResult = ReadFile(
        file,
        &snapshot,
        sizeof(snapshot),
        &bytesRead,
        nullptr);
    const DWORD readError = readResult ? ERROR_SUCCESS : GetLastError();
    CloseHandle(file);
    if (!readResult || bytesRead != sizeof(snapshot)) {
        if (errorOut != nullptr) {
            *errorOut = readError != ERROR_SUCCESS
                            ? readError
                            : ERROR_INVALID_DATA;
        }
        return false;
    }
    if (snapshot.magic != kProtocolMagic ||
        snapshot.version != kProtocolVersion) {
        if (errorOut != nullptr) {
            *errorOut = ERROR_REVISION_MISMATCH;
        }
        return false;
    }
    *data = snapshot.data;
    *generation = snapshot.generation;
    return true;
}

class AudioFlowApo
    : public ATL::CComObjectRootEx<ATL::CComMultiThreadModel>,
      public ATL::CComCoClass<AudioFlowApo, &kAudioFlowApoClsid>,
      public CBaseAudioProcessingObject,
      public IAudioSystemEffects {
public:
    AudioFlowApo()
        : CBaseAudioProcessingObject(kRegistrationProperties),
          processor_(nullptr),
          pendingProcessor_(nullptr),
          controlRunning_(false),
          resetRequested_(false),
          sampleRate_(0),
          channels_(0),
          bytesPerSample_(0),
          maxFrameCount_(0),
          outputMaxFrameCount_(0),
          silentTailSilentBlocks_(0),
          scratchA_(nullptr),
          scratchB_(nullptr),
          transitionOld_(nullptr),
          transitionNew_(nullptr),
          transitionTotalFrames_(0),
          transitionRemainingFrames_(0),
          appliedGeneration_(0),
          dspFormatSupported_(false),
          convolverLatencyActive_(false),
          childApo_(nullptr),
          childRealTime_(nullptr),
          childConfiguration_(nullptr),
          sharedConfigWatch_(nullptr),
          sharedConfigOpenError_(0) {
        g_activeObjects.fetch_add(1, std::memory_order_relaxed);
    }

    ~AudioFlowApo() override {
        DestroyProcessor();
        ReleaseChild();
        CloseSharedConfig();
        g_activeObjects.fetch_sub(1, std::memory_order_relaxed);
    }

    DECLARE_PROTECT_FINAL_CONSTRUCT()

    BEGIN_COM_MAP(AudioFlowApo)
    COM_INTERFACE_ENTRY(IAudioSystemEffects)
    COM_INTERFACE_ENTRY(IAudioProcessingObjectRT)
    COM_INTERFACE_ENTRY(IAudioProcessingObjectConfiguration)
    COM_INTERFACE_ENTRY(IAudioProcessingObject)
    END_COM_MAP()

    STDMETHODIMP Initialize(UINT32 dataSize, BYTE *data) override {
        AppendProbeLog(L"Initialize", static_cast<long>(dataSize));
        if (data == nullptr || dataSize == 0) {
            return E_INVALIDARG;
        }
        if (dataSize != sizeof(APOInitSystemEffects) &&
            dataSize != sizeof(APOInitSystemEffects2) &&
            dataSize != sizeof(APOInitSystemEffects3)) {
            return E_INVALIDARG;
        }

        DestroyProcessor();
        ReleaseChild();
        m_bIsInitialized = true;

        const auto *initialization =
            reinterpret_cast<const APOInitSystemEffects *>(data);
        wchar_t endpointGuid[64];
        CLSID originalClsid;
        const bool endpointGuidRead = ReadEndpointGuid(
                initialization->pAPOEndpointProperties,
                endpointGuid,
                sizeof(endpointGuid) / sizeof(endpointGuid[0]));
        AppendProbeLog(L"EndpointGuidRead", endpointGuidRead ? 1 : 0);
        CloseSharedConfig();
        bool sharedConfigAvailable = false;
        if (endpointGuidRead) {
            StringCchCopyW(
                endpointGuid_,
                sizeof(endpointGuid_) / sizeof(endpointGuid_[0]),
                endpointGuid);
            WriteEndpointReady(endpointGuid_, false);
            OpenSharedConfig();
            SharedEqData snapshotData{};
            uint64_t snapshotGeneration = 0;
            sharedConfigAvailable = TryReadSharedConfig(
                endpointGuid_,
                &snapshotData,
                &snapshotGeneration,
                &sharedConfigOpenError_);
        }
        AppendProbeLog(
            L"SharedConfigOpened",
            sharedConfigAvailable ? 1 : 0);
        AppendProbeLog(
            L"SharedConfigOpenError",
            static_cast<long>(sharedConfigOpenError_));
        const bool originalFound = endpointGuidRead &&
            ReadOriginalApoClsid(endpointGuid, &originalClsid);
        AppendProbeLog(L"OriginalApoFound", originalFound ? 1 : 0);
        if (originalFound) {
            const HRESULT createResult = CoCreateInstance(
                    originalClsid,
                    nullptr,
                    CLSCTX_INPROC_SERVER,
                    __uuidof(IAudioProcessingObject),
                    reinterpret_cast<void **>(&childApo_));
            AppendProbeLog(
                L"ChildCoCreate",
                static_cast<long>(createResult));
            if (SUCCEEDED(createResult)) {
                const HRESULT realTimeResult = childApo_->QueryInterface(
                    __uuidof(IAudioProcessingObjectRT),
                    reinterpret_cast<void **>(&childRealTime_));
                AppendProbeLog(
                    L"ChildRealTime",
                    static_cast<long>(realTimeResult));
                const HRESULT configurationResult = SUCCEEDED(realTimeResult)
                                                        ? childApo_->QueryInterface(
                                                              __uuidof(
                                                                  IAudioProcessingObjectConfiguration),
                                                              reinterpret_cast<void **>(
                                                                  &childConfiguration_))
                                                        : realTimeResult;
                AppendProbeLog(
                    L"ChildConfiguration",
                    static_cast<long>(configurationResult));
                HRESULT childInitializeResult = configurationResult;
                if (SUCCEEDED(configurationResult)) {
                    constexpr size_t childInitializationCapacity = 128;
                    if (dataSize <= childInitializationCapacity) {
                        BYTE childInitialization[childInitializationCapacity]{};
                        std::memcpy(childInitialization, data, dataSize);
                        reinterpret_cast<APOInitBaseStruct *>(childInitialization)
                            ->clsid = originalClsid;
                        childInitializeResult =
                            childApo_->Initialize(dataSize, childInitialization);
                    } else {
                        childInitializeResult = E_INVALIDARG;
                    }
                }
                AppendProbeLog(
                    L"ChildInitialize",
                    static_cast<long>(childInitializeResult));
                if (SUCCEEDED(childInitializeResult)) {
                    WriteEndpointChildState(endpointGuid_, true);
                    return S_OK;
                }
            }
            ReleaseChild();
            WriteEndpointChildState(endpointGuid_, false);
        } else {
            WriteEndpointChildState(endpointGuid_, true);
        }

        return S_OK;
    }

    STDMETHODIMP IsInputFormatSupported(
        IAudioMediaType *outputFormat,
        IAudioMediaType *requestedInputFormat,
        IAudioMediaType **supportedInputFormat) override {
        if (requestedInputFormat == nullptr || supportedInputFormat == nullptr) {
            return E_POINTER;
        }
        HRESULT result = E_FAIL;
        if (childApo_ != nullptr) {
            result = childApo_->IsInputFormatSupported(
                outputFormat,
                requestedInputFormat,
                supportedInputFormat);
            if (SUCCEEDED(result)) {
                return result;
            }
        }

        result = CBaseAudioProcessingObject::IsInputFormatSupported(
            outputFormat,
            requestedInputFormat,
            supportedInputFormat);
        if (result != S_OK) {
            return result;
        }

        UNCOMPRESSEDAUDIOFORMAT inputFormat{};
        UNCOMPRESSEDAUDIOFORMAT outputAudioFormat{};
        if (FAILED(requestedInputFormat->GetUncompressedAudioFormat(&inputFormat)) ||
            FAILED(outputFormat->GetUncompressedAudioFormat(&outputAudioFormat))) {
            return result;
        }
        if (inputFormat.dwSamplesPerFrame != outputAudioFormat.dwSamplesPerFrame) {
            outputFormat->AddRef();
            *supportedInputFormat = outputFormat;
            return S_FALSE;
        }
        return S_OK;
    }

    STDMETHODIMP LockForProcess(
        UINT32 inputCount,
        APO_CONNECTION_DESCRIPTOR **inputConnections,
        UINT32 outputCount,
        APO_CONNECTION_DESCRIPTOR **outputConnections) override {
        AppendProbeLog(L"LockForProcessInput", static_cast<long>(inputCount));
        HRESULT childResult = S_OK;
        if (childConfiguration_ != nullptr) {
            childResult = childConfiguration_->LockForProcess(
                inputCount, inputConnections, outputCount, outputConnections);
            AppendProbeLog(
                L"ChildLock",
                static_cast<long>(childResult));
            if (FAILED(childResult)) {
                // A vendor child APO may reject a format/chain the endpoint still
                // supports. Dropping the child keeps the endpoint alive and lets
                // AudioFlow's own DSP run, instead of failing audio construction.
                ReleaseChild();
                WriteEndpointChildState(endpointGuid_, false);
            }
        }

        const HRESULT baseResult = CBaseAudioProcessingObject::LockForProcess(
            inputCount, inputConnections, outputCount, outputConnections);
        if (FAILED(baseResult)) {
            if (childConfiguration_ != nullptr) {
                childConfiguration_->UnlockForProcess();
            }
            AppendProbeLog(L"BaseLock", static_cast<long>(baseResult));
            return baseResult;
        }

        DestroyProcessor();
        dspFormatSupported_ = false;

        if (inputCount != 1 || inputConnections == nullptr ||
            inputConnections[0] == nullptr ||
            inputConnections[0]->pFormat == nullptr) {
            UnlockForProcess();
            return E_INVALIDARG;
        }

        UNCOMPRESSEDAUDIOFORMAT inputFormat{};
        if (FAILED(inputConnections[0]->pFormat->GetUncompressedAudioFormat(&inputFormat))) {
            UnlockForProcess();
            return E_FAIL;
        }
        UNCOMPRESSEDAUDIOFORMAT outputFormat{};
        if (outputCount != 1 || outputConnections == nullptr ||
            outputConnections[0] == nullptr ||
            outputConnections[0]->pFormat == nullptr ||
            FAILED(outputConnections[0]->pFormat->GetUncompressedAudioFormat(&outputFormat))) {
            UnlockForProcess();
            return E_FAIL;
        }
        const uint32_t inputChannels = inputFormat.dwSamplesPerFrame;
        const uint32_t outputChannels = outputFormat.dwSamplesPerFrame;
        if (inputChannels == 0 || outputChannels == 0 ||
            (childRealTime_ == nullptr && inputChannels != outputChannels)) {
            UnlockForProcess();
            return APOERR_FORMAT_NOT_SUPPORTED;
        }
        bytesPerSample_ = inputFormat.dwBytesPerSampleContainer;
        if (bytesPerSample_ == 0) {
            UnlockForProcess();
            return E_FAIL;
        }
        const UNCOMPRESSEDAUDIOFORMAT &dspFormat =
            childRealTime_ != nullptr ? outputFormat : inputFormat;
        if (
            dspFormat.guidFormatType != KSDATAFORMAT_SUBTYPE_IEEE_FLOAT ||
            dspFormat.dwBytesPerSampleContainer != sizeof(float) ||
            dspFormat.dwSamplesPerFrame == 0) {
            AppendProbeLog(L"FormatRejected", 1);
            return S_OK;
        }
        dspFormatSupported_ = true;
        channels_ = dspFormat.dwSamplesPerFrame;

        SharedEqData sharedData{};
        uint64_t sharedGeneration = 0;
        if (sharedConfigWatch_ == nullptr && endpointGuid_[0] != L'\0') {
            OpenSharedConfig();
        }
        const bool hasSharedConfig = TryReadSharedConfig(
            endpointGuid_,
            &sharedData,
            &sharedGeneration,
            &sharedConfigOpenError_);
        AppendProbeLog(
            L"SharedConfigGeneration",
            static_cast<long>(sharedGeneration));

        sampleRate_ = dspFormat.fFramesPerSecond;
        outputMaxFrameCount_ = outputConnections[0]->u32MaxFrameCount;
        maxFrameCount_ = inputConnections[0]->u32MaxFrameCount;
        if (outputMaxFrameCount_ > maxFrameCount_) {
            maxFrameCount_ = outputMaxFrameCount_;
        }
        silentTailSilentBlocks_ = 0;
        const size_t scratchSamples =
            static_cast<size_t>(maxFrameCount_) *
            static_cast<size_t>(channels_);
        if (scratchSamples > 0) {
            scratchA_ = new (std::nothrow) float[scratchSamples];
            scratchB_ = new (std::nothrow) float[scratchSamples];
            if (scratchA_ == nullptr || scratchB_ == nullptr) {
                delete[] scratchA_;
                delete[] scratchB_;
                scratchA_ = nullptr;
                scratchB_ = nullptr;
            }
        }

        void *nextProcessor = nullptr;
        if (hasSharedConfig) {
            bool hasConvolver = false;
            if (CreateProcessor(sharedData, &nextProcessor, &hasConvolver) !=
                ProcessorBuildStatus::Error) {
                convolverLatencyActive_.store(
                    hasConvolver,
                    std::memory_order_release);
            }
        } else {
            AudioFlowDspBand band{};
            band.filter_type = 0;
            band.enabled = AUDIOFLOW_APO_PROBE_GAIN_DB == 0.0 ? 0U : 1U;
            band.frequency_hz = 1000.0;
            band.gain_db = AUDIOFLOW_APO_PROBE_GAIN_DB;
            band.q = 1.41;

            const uint32_t bandCount = band.enabled != 0 ? 1U : 0U;
            nextProcessor = audioflow_dsp_create(
                dspFormat.fFramesPerSecond,
                dspFormat.dwSamplesPerFrame,
                0.0,
                bandCount == 0 ? nullptr : &band,
                bandCount,
                nullptr,
                0);
        }
        processor_.store(nextProcessor, std::memory_order_release);
        appliedGeneration_ = hasSharedConfig ? sharedGeneration : 0;
        controlRunning_.store(true, std::memory_order_release);
        try {
            controlThread_ =
                std::thread(&AudioFlowApo::ControlLoop, this);
        } catch (...) {
            controlRunning_.store(false, std::memory_order_release);
        }
        WriteEndpointReady(
            endpointGuid_,
            dspFormatSupported_ &&
                controlRunning_.load(std::memory_order_acquire));
        AppendProbeLog(
            L"ProcessorCreated",
            nextProcessor == nullptr
                ? 0
                : static_cast<long>(dspFormat.dwSamplesPerFrame));
        AppendProbeLog(
            L"SampleRate",
            static_cast<long>(dspFormat.fFramesPerSecond));

        return S_OK;
    }

    STDMETHODIMP UnlockForProcess() override {
        DestroyProcessor();
        const HRESULT childResult = childConfiguration_ != nullptr
                                        ? childConfiguration_->UnlockForProcess()
                                        : S_OK;
        const HRESULT baseResult = CBaseAudioProcessingObject::UnlockForProcess();
        return FAILED(baseResult) ? baseResult : childResult;
    }

    STDMETHODIMP Reset() override {
        if (childApo_ != nullptr) {
            childApo_->Reset();
        }
        resetRequested_.store(true, std::memory_order_release);
        return CBaseAudioProcessingObject::Reset();
    }

    STDMETHODIMP GetLatency(HNSTIME *latency) override {
        if (latency == nullptr) {
            return E_POINTER;
        }
        if (!m_bIsLocked) {
            return APOERR_ALREADY_UNLOCKED;
        }
        HNSTIME totalLatency = 0;
        if (childApo_ != nullptr) {
            const HRESULT childResult = childApo_->GetLatency(&totalLatency);
            if (FAILED(childResult)) {
                return childResult;
            }
        }
        if (convolverLatencyActive_.load(std::memory_order_acquire) &&
            sampleRate_ > 0.0f) {
            const double convolverLatency100ns =
                static_cast<double>(kConvolverLatencyFrames) * 10'000'000.0 /
                static_cast<double>(sampleRate_);
            totalLatency += static_cast<HNSTIME>(std::llround(convolverLatency100ns));
        }
        *latency = totalLatency;
        return S_OK;
    }

#pragma AVRT_CODE_BEGIN
    STDMETHODIMP_(void) APOProcess(
        UINT32 inputCount,
        APO_CONNECTION_PROPERTY **inputConnections,
        UINT32 outputCount,
        APO_CONNECTION_PROPERTY **outputConnections) override {
        if (inputCount != 1 || outputCount != 1 || inputConnections == nullptr ||
            outputConnections == nullptr || inputConnections[0] == nullptr ||
            outputConnections[0] == nullptr) {
            return;
        }

        APO_CONNECTION_PROPERTY *input = inputConnections[0];
        APO_CONNECTION_PROPERTY *output = outputConnections[0];

        if (childRealTime_ != nullptr) {
            if (input->u32BufferFlags == BUFFER_VALID ||
                input->u32BufferFlags == BUFFER_SILENT) {
                childRealTime_->APOProcess(
                    inputCount,
                    inputConnections,
                    outputCount,
                    outputConnections);

                if (output->u32BufferFlags == BUFFER_VALID) {
                    if (output->pBuffer != 0 &&
                        output->u32ValidFrameCount != 0 &&
                        dspFormatSupported_) {
                        silentTailSilentBlocks_ = 0;
                        auto *destination =
                            reinterpret_cast<float *>(output->pBuffer);
                        ProcessBuffer(destination, output->u32ValidFrameCount);
                    }
                    return;
                }
                if (output->u32BufferFlags == BUFFER_SILENT) {
                    ProcessSilentInput(output->u32ValidFrameCount, output);
                    return;
                }
                ResetDspState();
                output->u32ValidFrameCount = 0;
                output->u32BufferFlags = BUFFER_INVALID;
                return;
            }
        }

        switch (input->u32BufferFlags) {
        case BUFFER_VALID: {
            const auto *source = reinterpret_cast<const float *>(input->pBuffer);
            auto *destination = reinterpret_cast<float *>(output->pBuffer);
            if (source == nullptr || destination == nullptr) {
                output->u32ValidFrameCount = 0;
                output->u32BufferFlags = BUFFER_INVALID;
                return;
            }

            if (source != destination) {
                const size_t frameBytes =
                    static_cast<size_t>(m_u32SamplesPerFrame) *
                    static_cast<size_t>(bytesPerSample_);
                std::memmove(
                    destination,
                    source,
                    static_cast<size_t>(input->u32ValidFrameCount) *
                        frameBytes);
            }
            if (dspFormatSupported_) {
                silentTailSilentBlocks_ = 0;
                ProcessBuffer(destination, input->u32ValidFrameCount);
            }

            output->u32ValidFrameCount = input->u32ValidFrameCount;
            output->u32BufferFlags = BUFFER_VALID;
            break;
        }
        case BUFFER_SILENT:
            ProcessSilentInput(input->u32ValidFrameCount, output);
            break;
        case BUFFER_INVALID:
        default:
            ResetDspState();
            output->u32ValidFrameCount = 0;
            output->u32BufferFlags = BUFFER_INVALID;
            break;
        }
    }
#pragma AVRT_CODE_END

private:
#pragma AVRT_CODE_BEGIN
    bool HasStatefulProcessor() const noexcept {
        void *active = processor_.load(std::memory_order_acquire);
        if (active != nullptr &&
            active != reinterpret_cast<void *>(kBypassTokenValue)) {
            return true;
        }
        if (transitionRemainingFrames_ > 0 &&
            ((transitionOld_ != nullptr &&
              transitionOld_ != reinterpret_cast<void *>(kBypassTokenValue)) ||
             (transitionNew_ != nullptr &&
              transitionNew_ != reinterpret_cast<void *>(kBypassTokenValue)))) {
            return true;
        }
        return false;
    }

    void ProcessSilentInput(
        uint32_t frameCount,
        APO_CONNECTION_PROPERTY *output) noexcept {
        constexpr uint32_t kSilentTailDecayBlocks = 4;
        constexpr float kSilenceFloorPeak = 1e-6f; // -120 dBFS
        const uint32_t maxRenderFrames =
            outputMaxFrameCount_ > 0 && outputMaxFrameCount_ < maxFrameCount_
                ? outputMaxFrameCount_
                : maxFrameCount_;
        const bool alreadyDecayed =
            silentTailSilentBlocks_ >= kSilentTailDecayBlocks &&
            transitionRemainingFrames_ == 0 &&
            pendingProcessor_.load(std::memory_order_acquire) == nullptr;
        const bool canRenderTail =
            dspFormatSupported_ &&
            !alreadyDecayed &&
            frameCount != 0 &&
            frameCount <= maxRenderFrames &&
            channels_ != 0 &&
            output != nullptr &&
            output->pBuffer != 0 &&
            HasStatefulProcessor();
        if (!canRenderTail) {
            // Cannot render the tail (or tail has decayed below -120 dBFS).
            // Emit BUFFER_SILENT so Windows Audio Engine silent-stream power
            // optimization and USB/Bluetooth idle standby work normally.
            if (output != nullptr) {
                output->u32ValidFrameCount = frameCount;
                output->u32BufferFlags = BUFFER_SILENT;
            }
            return;
        }
        const size_t sampleCount =
            static_cast<size_t>(frameCount) *
            static_cast<size_t>(channels_);
        // Zero and process directly in output->pBuffer so ProcessBuffer never
        // aliases scratchA_ during a crossfade (avoids overlapping memcpy UB
        // and eliminates an extra RT-thread memcpy).
        auto *destination = reinterpret_cast<float *>(output->pBuffer);
        std::memset(destination, 0, sampleCount * sizeof(float));
        ProcessBuffer(destination, frameCount);

        float peak = 0.0f;
        for (size_t i = 0; i < sampleCount; ++i) {
            const float mag = std::fabs(destination[i]);
            if (mag > peak) {
                peak = mag;
            }
        }
        if (peak <= kSilenceFloorPeak && transitionRemainingFrames_ == 0) {
            if (silentTailSilentBlocks_ < kSilentTailDecayBlocks) {
                ++silentTailSilentBlocks_;
            }
        } else {
            silentTailSilentBlocks_ = 0;
        }

        output->u32ValidFrameCount = frameCount;
        output->u32BufferFlags = BUFFER_VALID;
    }

    void ResetDspState() noexcept {
        silentTailSilentBlocks_ = 0;
        void *active = processor_.load(std::memory_order_acquire);
        if (active != nullptr &&
            active != reinterpret_cast<void *>(kBypassTokenValue)) {
            audioflow_dsp_reset(active);
        }
        if (transitionOld_ != nullptr &&
            transitionOld_ != reinterpret_cast<void *>(kBypassTokenValue)) {
            audioflow_dsp_reset(transitionOld_);
        }
        if (transitionNew_ != nullptr &&
            transitionNew_ != reinterpret_cast<void *>(kBypassTokenValue)) {
            audioflow_dsp_reset(transitionNew_);
        }
    }
#pragma AVRT_CODE_END

    void CloseSharedConfig() noexcept {
        if (sharedConfigWatch_ != nullptr) {
            FindCloseChangeNotification(sharedConfigWatch_);
            sharedConfigWatch_ = nullptr;
        }
    }

    void OpenSharedConfig() noexcept {
        if (sharedConfigWatch_ != nullptr) {
            return;
        }
        sharedConfigWatch_ = FindFirstChangeNotificationW(
            SharedSnapshotsDirectory(),
            FALSE,
            FILE_NOTIFY_CHANGE_FILE_NAME |
                FILE_NOTIFY_CHANGE_LAST_WRITE |
                FILE_NOTIFY_CHANGE_SIZE);
        if (sharedConfigWatch_ == INVALID_HANDLE_VALUE) {
            sharedConfigWatch_ = nullptr;
            sharedConfigOpenError_ = GetLastError();
        }
    }

    enum class ProcessorBuildStatus {
        Active,
        Bypass,
        Error,
    };

    ProcessorBuildStatus CreateProcessor(
        const SharedEqData &sharedData,
        void **outProcessor,
        bool *outHasConvolver) {
        *outProcessor = nullptr;
        *outHasConvolver = false;
        if (sampleRate_ == 0.0f || channels_ == 0) {
            return ProcessorBuildStatus::Bypass;
        }
        const bool eqActive = sharedData.enabled != 0;
        const bool convolverActive =
            sharedData.options.convolverEnabled != 0 &&
            sharedData.options.convolverIrHash != 0;
        const bool extrasActive =
            sharedData.options.limiterEnabled != 0 ||
            sharedData.options.crossfeedMode != 0 ||
            sharedData.options.channelMode != 0 ||
            sharedData.options.loudnessEnabled != 0 ||
            convolverActive ||
            (std::isfinite(sharedData.options.balanceDb) &&
             std::abs(sharedData.options.balanceDb) > 0.01);
        if (!eqActive && !extrasActive) {
            return ProcessorBuildStatus::Bypass;
        }

        // Snapshots live in a shared folder; never trust raw values from disk.
        const double rawGlobalGain = sharedData.globalGainDb;
        const double globalGain =
            eqActive && std::isfinite(rawGlobalGain)
                ? std::clamp(rawGlobalGain, -60.0, 0.0)
                : 0.0;
        auto sanitizeBand = [eqActive](const SharedBand &band) -> AudioFlowDspBand {
            const double rawFreq = band.frequencyHz;
            const double rawGain = band.gainDb;
            const double rawQ = band.q;
            return {
                band.filterType <= 4U ? band.filterType : 0U,
                (eqActive && band.enabled != 0U) ? 1U : 0U,
                std::isfinite(rawFreq)
                    ? std::clamp(rawFreq, 20.0, 20000.0)
                    : 1000.0,
                std::isfinite(rawGain)
                    ? std::clamp(rawGain, -12.0, 12.0)
                    : 0.0,
                std::isfinite(rawQ) ? std::clamp(rawQ, 0.1, 64.0) : 1.41};
        };

        AudioFlowDspBand left[kMaxBands]{};
        AudioFlowDspBand right[kMaxBands]{};
        for (size_t index = 0; index < kMaxBands; ++index) {
            left[index] = sanitizeBand(sharedData.left[index]);
            right[index] = sanitizeBand(sharedData.right[index]);
        }
        AudioFlowDspOptions dspOptions{};
        dspOptions.limiter_enabled = sharedData.options.limiterEnabled != 0 ? 1U : 0U;
        dspOptions.crossfeed_mode = sharedData.options.crossfeedMode <= 3U
                                        ? sharedData.options.crossfeedMode
                                        : 0U;
        dspOptions.channel_mode = sharedData.options.channelMode <= 2U
                                      ? sharedData.options.channelMode
                                      : 0U;
        dspOptions.loudness_enabled = sharedData.options.loudnessEnabled != 0 ? 1U : 0U;
        dspOptions.balance_db = std::isfinite(sharedData.options.balanceDb)
                                    ? std::clamp(sharedData.options.balanceDb, -12.0, 12.0)
                                    : 0.0;
        dspOptions.loudness_strength = std::isfinite(sharedData.options.loudnessStrength)
                                           ? std::clamp(sharedData.options.loudnessStrength, 0.0, 1.0)
                                           : 0.5;
        dspOptions.loudness_ref_volume = std::isfinite(sharedData.options.loudnessRefVolume)
                                             ? std::clamp(sharedData.options.loudnessRefVolume, 0.10, 1.0)
                                             : 0.75;
        dspOptions.current_volume = std::isfinite(sharedData.options.currentVolume)
                                        ? std::clamp(sharedData.options.currentVolume, 0.02, 1.0)
                                        : 0.75;
        void *proc = audioflow_dsp_create_v2(
            sampleRate_,
            channels_,
            globalGain,
            left,
            static_cast<uint32_t>(kMaxBands),
            (eqActive && sharedData.dualChannel != 0) ? right : nullptr,
            (eqActive && sharedData.dualChannel != 0)
                ? static_cast<uint32_t>(kMaxBands)
                : 0U,
            &dspOptions);
        if (proc == nullptr) {
            return ProcessorBuildStatus::Error;
        }
        if (convolverActive) {
            std::vector<uint8_t> irBytes;
            if (!TryReadEndpointIr(endpointGuid_, &irBytes)) {
                AppendProbeLog(L"ConvolverIrReadFailed", 1);
                audioflow_dsp_destroy(proc);
                return ProcessorBuildStatus::Error;
            }
            const uint64_t actualHash =
                Fnv1aBytesU64(irBytes.data(), irBytes.size());
            if (actualHash != sharedData.options.convolverIrHash) {
                AppendProbeLog(L"ConvolverIrHashMismatch", 1);
                audioflow_dsp_destroy(proc);
                return ProcessorBuildStatus::Error;
            }
            const double mix = std::isfinite(sharedData.options.convolverMix)
                                   ? std::clamp(sharedData.options.convolverMix, 0.0, 1.0)
                                   : 1.0;
            const double gainDb = std::isfinite(sharedData.options.convolverGainDb)
                                      ? std::clamp(sharedData.options.convolverGainDb, -24.0, 24.0)
                                      : 0.0;
            const uint32_t attachResult = audioflow_dsp_attach_convolver_wav(
                proc,
                irBytes.data(),
                irBytes.size(),
                mix,
                gainDb);
            if (attachResult == 0U) {
                AppendProbeLog(L"ConvolverAttachFailed", 1);
                audioflow_dsp_destroy(proc);
                return ProcessorBuildStatus::Error;
            }
            AppendProbeLog(L"ConvolverAttached", 1);
            *outHasConvolver = true;
        }
        *outProcessor = proc;
        return ProcessorBuildStatus::Active;
    }

    void DrainRetired() noexcept {
        for (auto &slot : retiredProcessors_) {
            void *retired = slot.exchange(nullptr, std::memory_order_acquire);
            if (retired != nullptr) {
                audioflow_dsp_destroy(retired);
            }
        }
        for (auto &slot : overflowRetired_) {
            void *overflow = slot.exchange(nullptr, std::memory_order_acquire);
            if (overflow != nullptr) {
                audioflow_dsp_destroy(overflow);
            }
        }
    }

    void ControlLoop() {
        // Heartbeat means the APO is locked and its control thread is alive.
        // It is intentionally not written from Initialize: a failed lock must
        // not look like a working install to the activation probe.
        WriteEndpointHeartbeat(endpointGuid_);
        const DWORD protocolVersion = static_cast<DWORD>(kProtocolVersion);
        SetEndpointRuntimeValue(
            endpointGuid_,
            L"ProtocolVersion",
            REG_DWORD,
            &protocolVersion,
            sizeof(protocolVersion));
        const DWORD zeroGr = 0U;
        SetEndpointRuntimeValue(
            endpointGuid_,
            L"LimiterGrMdb",
            REG_DWORD,
            &zeroGr,
            sizeof(zeroGr));
        lastReportedGrMdb_ = 0U;
        DWORD heldGrMdb = 0U;
        auto grHoldUntil = std::chrono::steady_clock::now();
        auto lastHeartbeat = std::chrono::steady_clock::now();
        while (controlRunning_.load(std::memory_order_acquire)) {
            bool shouldReadConfig = false;
            const DWORD waitMs = heldGrMdb > 0U ? 250U : 500U;
            if (sharedConfigWatch_ != nullptr) {
                const DWORD waitResult =
                    WaitForSingleObject(sharedConfigWatch_, waitMs);
                if (waitResult == WAIT_OBJECT_0) {
                    shouldReadConfig = true;
                    if (!FindNextChangeNotification(sharedConfigWatch_)) {
                        sharedConfigOpenError_ = GetLastError();
                        CloseSharedConfig();
                    }
                } else if (waitResult != WAIT_TIMEOUT) {
                    sharedConfigOpenError_ = GetLastError();
                    CloseSharedConfig();
                }
            } else {
                std::this_thread::sleep_for(std::chrono::milliseconds(waitMs));
                shouldReadConfig = true;
            }
            if (!controlRunning_.load(std::memory_order_acquire)) {
                break;
            }
            const auto now = std::chrono::steady_clock::now();
            // Startup already wrote an immediate heartbeat above; steady-state
            // refreshes every 5s (matching HEARTBEAT_STALE_SECS = 15s) to cut
            // idle HKLM registry writes by 80%.
            if (now - lastHeartbeat >= std::chrono::seconds(5)) {
                WriteEndpointHeartbeat(endpointGuid_);
                lastHeartbeat = now;
            }
            {
                void *activeProc = processor_.load(std::memory_order_acquire);
                const DWORD freshGrMdb =
                    (activeProc != nullptr &&
                     activeProc != reinterpret_cast<void *>(kBypassTokenValue))
                        ? static_cast<DWORD>(audioflow_dsp_take_peak_gr_mdb(activeProc))
                        : 0U;
                // Hold transient limiter peaks for 1.5s so slower UI polling does not
                // miss short hits between 250ms control ticks.
                if (freshGrMdb > 0U &&
                    (freshGrMdb >= heldGrMdb || now >= grHoldUntil)) {
                    heldGrMdb = freshGrMdb;
                    grHoldUntil = now + std::chrono::milliseconds(1500);
                } else if (now >= grHoldUntil) {
                    heldGrMdb = freshGrMdb;
                }
                const DWORD reportedGrMdb =
                    (activeProc == nullptr ||
                     activeProc == reinterpret_cast<void *>(kBypassTokenValue))
                        ? 0U
                        : heldGrMdb;
                if (reportedGrMdb != lastReportedGrMdb_) {
                    SetEndpointRuntimeValue(
                        endpointGuid_,
                        L"LimiterGrMdb",
                        REG_DWORD,
                        &reportedGrMdb,
                        sizeof(reportedGrMdb));
                    lastReportedGrMdb_ = reportedGrMdb;
                }
            }
            if (sharedConfigWatch_ == nullptr && endpointGuid_[0] != L'\0') {
                OpenSharedConfig();
                if (sharedConfigWatch_ != nullptr) {
                    shouldReadConfig = true;
                }
                AppendProbeLog(
                    L"SharedConfigReopened",
                    sharedConfigWatch_ == nullptr ? 0 : 1);
                AppendProbeLog(
                    L"SharedConfigOpenError",
                    static_cast<long>(sharedConfigOpenError_));
            }

            if (!shouldReadConfig) {
                DrainRetired();
                continue;
            }

            SharedEqData data{};
            uint64_t generation = 0;
            if (!TryReadSharedConfig(
                    endpointGuid_,
                    &data,
                    &generation,
                    &sharedConfigOpenError_) ||
                generation == appliedGeneration_) {
                DrainRetired();
                continue;
            }

            void *prepared = nullptr;
            bool hasConvolver = false;
            const ProcessorBuildStatus buildStatus =
                CreateProcessor(data, &prepared, &hasConvolver);
            if (buildStatus == ProcessorBuildStatus::Error) {
                // Transient IR read/hash/attach error: keep the previous
                // processor running and do not advance appliedGeneration_ so
                // the next poll/notification retries cleanly instead of
                // permanently bypassing PEQ/limiter.
                DrainRetired();
                continue;
            }
            convolverLatencyActive_.store(
                hasConvolver,
                std::memory_order_release);
            void *pending = buildStatus == ProcessorBuildStatus::Active
                                ? prepared
                                : reinterpret_cast<void *>(
                                      kBypassTokenValue);
            appliedGeneration_ = generation;
            SetEndpointRuntimeValue(
                endpointGuid_,
                L"Generation",
                REG_QWORD,
                &generation,
                sizeof(generation));
            void *previous = pendingProcessor_.exchange(
                pending,
                std::memory_order_release);
            if (previous != nullptr &&
                previous != reinterpret_cast<void *>(kBypassTokenValue)) {
                audioflow_dsp_destroy(previous);
            }
            DrainRetired();
        }
        DrainRetired();
    }

#pragma AVRT_CODE_BEGIN
    void RetireProcessor(void *processor) noexcept {
        if (processor == nullptr ||
            processor == reinterpret_cast<void *>(kBypassTokenValue)) {
            return;
        }
        for (auto &slot : retiredProcessors_) {
            void *empty = nullptr;
            if (slot.compare_exchange_strong(
                    empty,
                    processor,
                    std::memory_order_release,
                    std::memory_order_relaxed)) {
                return;
            }
        }
        // Last-resort fallback slots reclaimed by DrainRetired() on the control
        // thread. RetireProcessor is called from ProcessBuffer (RT thread), so
        // we must NEVER call audioflow_dsp_destroy (Rust heap free) here: heap
        // locks can cause priority inversion and audible glitches.
        for (auto &slot : overflowRetired_) {
            void *empty = nullptr;
            if (slot.compare_exchange_strong(
                    empty,
                    processor,
                    std::memory_order_release,
                    std::memory_order_relaxed)) {
                return;
            }
        }
        // Beyond 96 simultaneously uncollected retirements (requires >1.4s of
        // complete control-thread starvation at 15ms crossfade), intentionally
        // leak the processor rather than risk freeing memory on the RT thread.
    }

    void ProcessBuffer(float *buffer, uint32_t frameCount) noexcept {
        if (buffer == nullptr || frameCount == 0) {
            return;
        }
        if (resetRequested_.exchange(false, std::memory_order_acquire)) {
            ResetDspState();
        }

        void *active = processor_.load(std::memory_order_acquire);
        if (transitionRemainingFrames_ == 0) {
            void *pending =
                pendingProcessor_.exchange(nullptr, std::memory_order_acquire);
            if (pending != nullptr) {
                void *next =
                    pending == reinterpret_cast<void *>(kBypassTokenValue)
                        ? nullptr
                        : pending;
                if (scratchA_ != nullptr && scratchB_ != nullptr &&
                    frameCount <= maxFrameCount_) {
                    transitionOld_ = active;
                    transitionNew_ = next;
                    transitionTotalFrames_ =
                        sampleRate_ > 0.0f
                            ? std::max(
                                  1U,
                                  static_cast<uint32_t>(sampleRate_ * 0.015f))
                            : 1U;
                    transitionRemainingFrames_ = transitionTotalFrames_;
                    processor_.store(next, std::memory_order_release);
                    active = next;
                } else {
                    RetireProcessor(active);
                    processor_.store(next, std::memory_order_release);
                    active = next;
                }
            }
        }

        const size_t sampleCount =
            static_cast<size_t>(frameCount) *
            static_cast<size_t>(channels_);
        if (transitionRemainingFrames_ > 0) {
            if (scratchA_ != nullptr && scratchB_ != nullptr &&
                frameCount <= maxFrameCount_) {
                std::memcpy(scratchA_, buffer, sampleCount * sizeof(float));
                std::memcpy(scratchB_, buffer, sampleCount * sizeof(float));
                if (transitionOld_ != nullptr) {
                    audioflow_dsp_process(
                        transitionOld_,
                        scratchA_,
                        scratchA_,
                        frameCount);
                }
                if (transitionNew_ != nullptr) {
                    audioflow_dsp_process(
                        transitionNew_,
                        scratchB_,
                        scratchB_,
                        frameCount);
                }

                const uint32_t elapsedBefore =
                    transitionTotalFrames_ - transitionRemainingFrames_;
                for (uint32_t frame = 0; frame < frameCount; ++frame) {
                    const uint32_t elapsed = std::min(
                        transitionTotalFrames_,
                        elapsedBefore + frame);
                    const float mix =
                        static_cast<float>(elapsed) /
                        static_cast<float>(transitionTotalFrames_);
                    const float direct = 1.0f - mix;
                    const size_t offset =
                        static_cast<size_t>(frame) *
                        static_cast<size_t>(channels_);
                    for (uint32_t channel = 0; channel < channels_; ++channel) {
                        buffer[offset + channel] =
                            scratchA_[offset + channel] * direct +
                            scratchB_[offset + channel] * mix;
                    }
                }

                transitionRemainingFrames_ =
                    transitionRemainingFrames_ > frameCount
                        ? transitionRemainingFrames_ - frameCount
                        : 0U;
                if (transitionRemainingFrames_ == 0) {
                    RetireProcessor(transitionOld_);
                    transitionOld_ = nullptr;
                    transitionNew_ = nullptr;
                }
                return;
            }
            // Buffer exceeded maxFrameCount_ mid-crossfade: finish transition
            // immediately so transitionOld_ is retired instead of stalling.
            RetireProcessor(transitionOld_);
            transitionOld_ = nullptr;
            transitionNew_ = nullptr;
            transitionRemainingFrames_ = 0;
        }

        if (active != nullptr &&
            active != reinterpret_cast<void *>(kBypassTokenValue)) {
            audioflow_dsp_process(active, buffer, buffer, frameCount);
        }
    }
#pragma AVRT_CODE_END

    void DestroyProcessor() noexcept {
        controlRunning_.store(false, std::memory_order_release);
        convolverLatencyActive_.store(false, std::memory_order_release);
        if (controlThread_.joinable()) {
            controlThread_.join();
        }
        if (endpointGuid_[0] != L'\0') {
            const DWORD zeroGr = 0U;
            SetEndpointRuntimeValue(
                endpointGuid_,
                L"LimiterGrMdb",
                REG_DWORD,
                &zeroGr,
                sizeof(zeroGr));
            lastReportedGrMdb_ = 0U;
        }
        resetRequested_.store(false, std::memory_order_release);
        bytesPerSample_ = 0;

        void *active =
            processor_.exchange(nullptr, std::memory_order_acq_rel);
        void *pending =
            pendingProcessor_.exchange(nullptr, std::memory_order_acq_rel);
        RetireProcessor(active);
        RetireProcessor(transitionOld_);
        RetireProcessor(pending);
        transitionOld_ = nullptr;
        transitionNew_ = nullptr;
        transitionRemainingFrames_ = 0;
        transitionTotalFrames_ = 0;
        DrainRetired();
        delete[] scratchA_;
        delete[] scratchB_;
        scratchA_ = nullptr;
        scratchB_ = nullptr;
    }

    void ReleaseChild() noexcept {
        if (childConfiguration_ != nullptr) {
            childConfiguration_->Release();
            childConfiguration_ = nullptr;
        }
        if (childRealTime_ != nullptr) {
            childRealTime_->Release();
            childRealTime_ = nullptr;
        }
        if (childApo_ != nullptr) {
            childApo_->Release();
            childApo_ = nullptr;
        }
    }

    std::atomic<void *> processor_;
    std::atomic<void *> pendingProcessor_;
    std::atomic<bool> controlRunning_;
    std::atomic<bool> resetRequested_;
    std::thread controlThread_;
    float sampleRate_;
    uint32_t channels_;
    uint32_t bytesPerSample_;
    uint32_t maxFrameCount_;
    uint32_t outputMaxFrameCount_;
    uint32_t silentTailSilentBlocks_;
    float *scratchA_;
    float *scratchB_;
    void *transitionOld_;
    void *transitionNew_;
    uint32_t transitionTotalFrames_;
    uint32_t transitionRemainingFrames_;
    uint64_t appliedGeneration_;
    std::atomic<void *> retiredProcessors_[32]{};
    std::atomic<void *> overflowRetired_[64]{};
    bool dspFormatSupported_;
    std::atomic<bool> convolverLatencyActive_;
    IAudioProcessingObject *childApo_;
    IAudioProcessingObjectRT *childRealTime_;
    IAudioProcessingObjectConfiguration *childConfiguration_;
    HANDLE sharedConfigWatch_;
    DWORD sharedConfigOpenError_;
    DWORD lastReportedGrMdb_{UINT32_MAX};
    wchar_t endpointGuid_[64]{};

public:
    static const CRegAPOProperties<1> kRegistrationProperties;
};

const CRegAPOProperties<1> AudioFlowApo::kRegistrationProperties(
    kAudioFlowApoClsid,
    L"AudioFlow APO",
    L"AudioFlow",
    0,
    1,
    __uuidof(IAudioProcessingObject),
    static_cast<APO_FLAG>(
        APO_FLAG_SAMPLESPERFRAME_MUST_MATCH |
        APO_FLAG_FRAMESPERSECOND_MUST_MATCH |
        APO_FLAG_BITSPERSAMPLE_MUST_MATCH |
        APO_FLAG_INPLACE));

class AudioFlowClassFactory final : public IClassFactory {
public:
    AudioFlowClassFactory() : refCount_(1) {
        g_activeObjects.fetch_add(1, std::memory_order_relaxed);
    }

    ~AudioFlowClassFactory() {
        g_activeObjects.fetch_sub(1, std::memory_order_relaxed);
    }

    STDMETHODIMP QueryInterface(REFIID interfaceId, void **interfaceOut) override {
        if (interfaceOut == nullptr) {
            return E_POINTER;
        }
        *interfaceOut = nullptr;
        if (interfaceId == __uuidof(IUnknown) ||
            interfaceId == __uuidof(IClassFactory)) {
            *interfaceOut = static_cast<IClassFactory *>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }

    STDMETHODIMP_(ULONG) AddRef() override {
        return static_cast<ULONG>(
            refCount_.fetch_add(1, std::memory_order_relaxed) + 1);
    }

    STDMETHODIMP_(ULONG) Release() override {
        const ULONG remaining =
            static_cast<ULONG>(refCount_.fetch_sub(1, std::memory_order_acq_rel) - 1);
        if (remaining == 0) {
            delete this;
        }
        return remaining;
    }

    STDMETHODIMP CreateInstance(
        IUnknown *outerUnknown,
        REFIID interfaceId,
        void **interfaceOut) override {
        return AudioFlowApo::_CreatorClass::CreateInstance(
            outerUnknown,
            interfaceId,
            interfaceOut);
    }

    STDMETHODIMP LockServer(BOOL lock) override {
        if (lock != FALSE) {
            g_serverLocks.fetch_add(1, std::memory_order_relaxed);
        } else {
            g_serverLocks.fetch_sub(1, std::memory_order_relaxed);
        }
        return S_OK;
    }

private:
    std::atomic<ULONG> refCount_;
};

LSTATUS SetRegistryString(
    HKEY key,
    const wchar_t *valueName,
    const wchar_t *value) {
    const DWORD byteCount =
        static_cast<DWORD>((wcslen(value) + 1) * sizeof(wchar_t));
    return RegSetValueExW(
        key,
        valueName,
        0,
        REG_SZ,
        reinterpret_cast<const BYTE *>(value),
        byteCount);
}

HRESULT RegisterComServer() {
    wchar_t modulePath[32768];
    const DWORD modulePathLength =
        GetModuleFileNameW(g_module, modulePath, static_cast<DWORD>(
                                                   sizeof(modulePath) /
                                                   sizeof(modulePath[0])));
    if (modulePathLength == 0 ||
        modulePathLength >= sizeof(modulePath) / sizeof(modulePath[0])) {
        return HRESULT_FROM_WIN32(GetLastError());
    }

    wchar_t clsidText[64];
    if (StringFromGUID2(kAudioFlowApoClsid, clsidText, 64) == 0) {
        return E_FAIL;
    }

    wchar_t clsidPath[256];
    if (swprintf_s(
            clsidPath,
            L"SOFTWARE\\Classes\\CLSID\\%ls",
            clsidText) < 0) {
        return E_FAIL;
    }

    HKEY clsidKey = nullptr;
    LSTATUS status =
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            clsidPath,
            0,
            nullptr,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            nullptr,
            &clsidKey,
            nullptr);
    if (status != ERROR_SUCCESS) {
        return HRESULT_FROM_WIN32(status);
    }
    status = SetRegistryString(
        clsidKey,
        nullptr,
        L"AudioFlow APO");
    RegCloseKey(clsidKey);
    if (status != ERROR_SUCCESS) {
        return HRESULT_FROM_WIN32(status);
    }

    wchar_t inprocPath[320];
    if (swprintf_s(
            inprocPath,
            L"SOFTWARE\\Classes\\CLSID\\%ls\\InprocServer32",
            clsidText) < 0) {
        return E_FAIL;
    }
    HKEY inprocKey = nullptr;
    status = RegCreateKeyExW(
        HKEY_LOCAL_MACHINE,
        inprocPath,
        0,
        nullptr,
        REG_OPTION_NON_VOLATILE,
        KEY_WRITE,
        nullptr,
        &inprocKey,
        nullptr);
    if (status != ERROR_SUCCESS) {
        return HRESULT_FROM_WIN32(status);
    }
    status = SetRegistryString(inprocKey, nullptr, modulePath);
    if (status == ERROR_SUCCESS) {
        status = SetRegistryString(inprocKey, L"ThreadingModel", L"Both");
    }
    RegCloseKey(inprocKey);
    return status == ERROR_SUCCESS ? S_OK : HRESULT_FROM_WIN32(status);
}

void UnregisterComServer() {
    wchar_t clsidText[64];
    if (StringFromGUID2(kAudioFlowApoClsid, clsidText, 64) == 0) {
        return;
    }

    wchar_t clsidPath[256];
    if (swprintf_s(
            clsidPath,
            L"SOFTWARE\\Classes\\CLSID\\%ls",
            clsidText) >= 0) {
        RegDeleteTreeW(HKEY_LOCAL_MACHINE, clsidPath);
    }
}

} // namespace

STDAPI DllGetClassObject(
    REFCLSID classId,
    REFIID interfaceId,
    void **interfaceOut) {
    if (interfaceOut == nullptr) {
        return E_POINTER;
    }
    *interfaceOut = nullptr;
    if (classId != kAudioFlowApoClsid) {
        return CLASS_E_CLASSNOTAVAILABLE;
    }

    auto *factory = new (std::nothrow) AudioFlowClassFactory();
    if (factory == nullptr) {
        return E_OUTOFMEMORY;
    }
    const HRESULT result = factory->QueryInterface(interfaceId, interfaceOut);
    factory->Release();
    return result;
}

STDAPI DllCanUnloadNow(void) {
    return SUCCEEDED(g_atlModule.DllCanUnloadNow()) &&
                   g_activeObjects.load(std::memory_order_acquire) == 0 &&
                   g_serverLocks.load(std::memory_order_acquire) == 0
               ? S_OK
               : S_FALSE;
}

STDAPI DllRegisterServer(void) {
    const HRESULT registrationResult =
        RegisterAPO(&AudioFlowApo::kRegistrationProperties.m_Properties);
    if (FAILED(registrationResult)) {
        return registrationResult;
    }
    const HRESULT comResult = RegisterComServer();
    if (FAILED(comResult)) {
        UnregisterAPO(kAudioFlowApoClsid);
    }
    return comResult;
}

STDAPI DllUnregisterServer(void) {
    const HRESULT registrationResult = UnregisterAPO(kAudioFlowApoClsid);
    UnregisterComServer();
    return registrationResult;
}

BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, LPVOID reserved) {
    if (reason == DLL_PROCESS_ATTACH) {
        g_module = module;
        DisableThreadLibraryCalls(module);
    }
    return g_atlModule.DllMain(reason, reserved);
}
