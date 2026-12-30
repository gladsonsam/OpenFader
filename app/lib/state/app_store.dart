// Central store: live engine binding with optimistic-write plus confirm and coalesced sends.
// One store implements the mixer, meters, and channel contracts over constructor
// injection. The shell owns the single 80 ms ticker; screens own no timer.
// Per-strip control state rides stable notifiers updated in place, while structural
// state notifies through ChangeNotifier.
// Mapping gaps, honest not faked: channel writes use canonical desk leaves translated
// in deskLeaf; EQ and dynamics edits stay disabled until the desk value arrives;
// bus selection exposes sends on the surface and the matching master without changing routing; binary frames
// ride the hot path while poll stays the JSON fallback.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../core/inner_words.dart';
import '../core/plain_error.dart';
import '../core/prepared_show.dart';
import '../core/access_limits.dart';
import '../core/mix_draft.dart';
import '../core/mix_copy.dart';
import '../core/gain_fader.dart';
import '../core/send_receipt.dart';
import '../core/musician_target.dart';
import '../core/local_group.dart';
import '../core/monitor_group.dart';
import '../core/monitor_preset.dart';
import '../core/monitor_preset_store.dart';
import '../core/send_tap_batch.dart';
import '../core/mixer_name.dart';
import '../core/native_library.dart';
import '../core/routing_access.dart';
import '../core/scene_file.dart';
import '../core/setup_action.dart';
import '../core/stored_lan.dart';
import '../core/steady_clock.dart';
import '../settings/mixer_scopes.dart';
import '../settings/prefs.dart';
import '../settings/monitor_presets.dart';
import '../settings/mix_draft_storage.dart';

import '../core/channel_views.dart';
import '../core/mixer_provider_policy.dart';
import '../core/model_names.dart';
import '../core/output_eq.dart';
import '../core/output_processing.dart';
import '../core/output_meters.dart';
import '../core/output_presets.dart';
import '../core/preset_list.dart';
import '../core/fx_preset_store.dart';
import '../core/fx_presets.dart';
import '../settings/fx_presets.dart';
import '../core/output_geq.dart';
import '../core/audio_spectrum_peaks.dart';
import '../core/feedback_eq.dart';
import '../core/gain_compensation.dart';
import '../core/channel_name.dart';
import '../core/channel_clipboard.dart';
import '../core/channel_preset_store.dart';
import '../settings/backup.dart';
import '../settings/channel_presets.dart';
import '../core/coalescer.dart';
import '../core/processor_presets.dart';
import '../settings/processor_presets.dart';
import '../core/fader_law.dart' show lawForDriver;
import '../core/take_check.dart';
import '../core/take_mix.dart';
import '../core/live_help.dart';
import '../core/store.dart' as ps;
import '../engine.dart';
import '../palette.dart';
import '../u4law.dart';
import '../screens/channel.dart';
import '../screens/meters.dart';
import '../mixer/store.dart';
import '../mixer/pan_control.dart';
import '../mixer/page_layout.dart';

export '../core/musician_target.dart' show MusicianTargetGesture, MusicianTargetLevel;

part 'app_store_access.dart';
part 'app_store_mix_draft.dart';
part 'app_store_mix_copy.dart';
part 'app_store_gain_fader.dart';
part 'app_store_monitor_presets.dart';
part 'app_store_route_step.dart';
part 'app_store_level_fade.dart';
part 'app_store_input_link.dart';
part 'app_store_layer_actions.dart';
part 'app_store_let_go.dart';
part 'app_store_local_group.dart';
part 'app_store_processor_group.dart';
part 'app_store_monitor_group.dart';
part 'app_store_send_tap_batch.dart';
part 'app_store_musician.dart';
part 'app_store_musician_target.dart';

part 'app_store_library.dart';
part 'app_store_mixer_name.dart';
part 'app_store_native_library.dart';
part 'app_store_scene_file.dart';
part 'app_store_prepared.dart';
part 'app_store_lan.dart';
part 'app_store_setup_action.dart';
part 'app_store_appearance.dart';
part 'app_store_assignments.dart';
part 'app_store_shared_settings.dart';
part 'app_store_undo.dart';
part 'app_store_presets.dart';
part 'app_store_preset_pairs.dart';
part 'app_store_input_clipboard.dart';
part 'app_store_channel_clipboard.dart';
part 'app_store_channel_presets.dart';
part 'app_store_input_processor_guard.dart';
part 'app_store_input_processor_recall.dart';
part 'app_store_session.dart';
part 'app_store_poll.dart';
part 'app_store_meters.dart';
part 'app_store_feedback_eq.dart';
part 'app_store_gain_compensation.dart';
part 'app_store_fx.dart';
part 'app_store_strip_parts.dart';
part 'app_store_strips.dart';
part 'app_store_pan.dart';
part 'app_store_solo.dart';
part 'app_store_manual_solo.dart';
part 'app_store_strip_values.dart';
part 'app_store_send_edits.dart';
part 'app_store_send_context.dart';
part 'app_store_control_groups.dart';
part 'app_store_channel.dart';
part 'app_store_input.dart';
part 'app_store_linked_edits.dart';
part 'app_store_eq_motion.dart';
part 'app_store_channel_fix.dart';
part 'app_store_channel_mix.dart';
part 'app_store_live_help.dart';
part 'app_store_destinations.dart';
part 'app_store_outputs.dart';
part 'app_store_output_relationships.dart';
part 'app_store_output_presets.dart';
part 'app_store_fx_presets.dart';

String _providerLeaf(EngineState engine, String leaf) =>
    mixerProviderPolicy(engine.driver).parameterLeaf(AppStore.deskLeaf(leaf));

double _linToDb(double l) => l.isNaN
    ? double.nan
    : (l <= 0 || !l.isFinite)
    ? double.negativeInfinity
    : 20 * math.log(l) / math.ln10;

// Shared composition context: module contracts declare the state and hooks each
// responsibility supplies. Only AppStore composes their concrete implementations.
abstract class _AppStoreContext extends ChangeNotifier
    implements
        MixerStore,
        MetersStore,
        ChannelStore,
        InputProcessorPresetStore,
        ChannelPresetStore,
        OutputProcessingStore,
        _AppStoreOutputsContract,
        _AppStoreOutputRelationshipsContract,
        _AppStoreOutputPresetsContract,
        _AppStoreFxPresetsContract,
        _AppStoreCoreContract,
        _AppStoreMixDraftContract,
        _AppStoreMixCopyContract,
        _AppStoreGainFadersContract,
        _AppStoreRouteStepContract,
        _AppStoreLevelFadesContract,
        _AppStoreInputLinkContract,
        _AppStoreLayerActionsContract,
        _AppStoreLetGoContract,
        _AppStoreLocalGroupContract,
        _AppStoreMonitorGroupContract,
        _AppStoreSendTapsContract,
        _AppStoreLibraryContract,
        _AppStoreMixerNameContract,
        _AppStoreNativeLibraryContract,
        _AppStoreSceneFileContract,
        _AppStorePreparedContract,
        _AppStoreLanContract,
        _AppStoreSetupActionContract,
        _AppStoreAppearanceContract,
        _AppStoreAssignmentsContract,
        _AppStoreSharedSettingsContract,
        _AppStoreLiveHelpContract,
        _AppStoreUndoContract,
        _AppStorePresetsContract,
        _AppStoreSessionContract,
        _AppStorePollContract,
        _AppStoreMetersContract,
        _AppStoreFeedbackEqContract,
        _AppStoreGainContract,
        _AppStoreFxContract,
        _AppStoreStripsContract,
        _AppStoreSendEditsContract,
        _AppStoreChannelContract,
        _AppStoreEqMotionContract,
        _AppStoreDestinationsContract,
        _AppStoreAccessContract {
  /// Which strip has which control, for as long as these three stay the same.
  final _stripParams = <(int, String), bool>{};
  Object? _stripParamStrips, _stripParamMetadata, _stripParamTopology;
}

abstract interface class _AppStoreCoreContract {
  EngineApi get _api;
  String get _clientId;
  set _clientId(String value);
  WriteCoalescer get _coalescer;
  EngineState get engine;
  bool get _polling;
  set _polling(bool value);
  bool get _binaryMeters;
  set _binaryMeters(bool value);
  ps.StoreMaps get _maps;
  Map<String, (int, int)>? get _bankRangesCache;
  set _bankRangesCache(Map<String, (int, int)>? value);
  List<Strip>? get _stripsCache;
  set _stripsCache(List<Strip>? value);
  List<MixerBank>? get _banksCache;
  set _banksCache(List<MixerBank>? value);
  List<MixerBusRow>? get _busRowsCache;
  set _busRowsCache(List<MixerBusRow>? value);
  List<BridgeGroup>? get _groupsCache;
  set _groupsCache(List<BridgeGroup>? value);
  List<ChannelSendVm>? get _sendsCache;
  ChannelColorChoice? channelColorChoice(int channel);
  set _sendsCache(List<ChannelSendVm>? value);
  void _invalidateDerived();

  /// Notifies that another channel is open and nothing else has changed.
  void _notifyOpenChannel();
  double _nowMs();
}

// Composition and resource lifetime only. Responsibility modules own their state
// and expose explicit dependencies; the public store contracts are unchanged.
class AppStore extends _AppStoreContext
    with
        _AppStoreAccess,
        _AppStoreMixCopy,
        _AppStoreRouteStep,
        _AppStoreLevelFades,
        _AppStoreInputLink,
        _AppStoreLibrary,
        _AppStoreMonitorPresets,
        _AppStoreMixerName,
        _AppStoreNativeLibrary,
        _AppStoreSceneFiles,
        _AppStorePrepared,
        _AppStoreLan,
        _AppStoreSetupAction,
        _AppStoreAppearance,
        _AppStoreAssignments,
        _AppStoreSharedSettings,
        _AppStoreChannelFix,
        _AppStoreLiveHelp,
        _AppStoreChannelMix,
        _AppStoreUndo,
        _AppStorePresets,
        _AppStoreChannelPresets,
        _AppStoreSession,
        _AppStorePoll,
        _AppStoreMeters,
        _AppStoreFeedbackEq,
        _AppStoreGain,
        _AppStoreFx,
        _AppStoreStrips,
        _AppStoreLayerActions,
        _AppStoreLetGo,
        _AppStoreSendEdits,
        _AppStoreMixDrafts,
        _AppStoreLocalGroups,
        _AppStoreMonitorGroups,
        _AppStoreSendTaps,
        _AppStoreChannel,
        _AppStoreInput,
        _AppStoreGainFaders,
        _AppStoreEqMotion,
        _AppStoreDestinations,
        _AppStoreOutputs,
        _AppStoreOutputRelationships,
        _AppStoreOutputPresets,
        _AppStoreFxPresets
    implements MixerStore, MetersStore, ChannelStore, OutputProcessingStore {
  @override
  bool _stripRoutes(int ch) =>
      stripHasGroups(ch) ||
      stripSends.any((send) => stripHasSend(ch, send.key));

  AppStore(this._api, this._clientId)
    : _coalescer = WriteCoalescer(TimerCoalescerClock()) {
    _blockedAccess = PrefsService.instance.blockedAccess;
    _accessRevision = PrefsService.instance.accessRevision;
    PrefsService.instance.addListener(_accessChanged);
    PrefsService.instance.addListener(_soloPrefsChanged);
    _openLocalDraft();
  }

  @override
  late final _MusicianTargets _musicianTargets = _MusicianTargets(this);
  void _targetProfileChanged() => notifyListeners();

  /// Counts every change except which channel is open.
  int get contentRevision => _contentRevision;
  int _contentRevision = 0;

  @override
  void notifyListeners() {
    _contentRevision++;
    super.notifyListeners();
  }

  @override
  void _notifyOpenChannel() => super.notifyListeners();

  @override
  final EngineApi _api;

  /// The mixer is shown from memory and cannot be used.
  @override
  bool get lastKnown => _api is LastKnownEngine;

  /// Every control frame, before it is applied.
  @override
  void Function(Map<String, dynamic> frame)? onFrame;

  /// The connection is lost, but the values of before are still there. They
  /// are gone once this is done.
  @override
  Future<void> Function()? beforeLoss;

  /// Set by the shell. Ends what fingers and the mouse hold on the page.
  @override
  void Function()? letGo;
  @override
  String _clientId;
  @override
  final WriteCoalescer _coalescer;

  @override
  final EngineState engine = EngineState();
  @override
  bool _polling = false;
  // A stale library without pollBinary latches binary off, so JSON meters keep rendering.

  @override
  bool _binaryMeters = true;
  @override
  final ps.StoreMaps _maps = ps.StoreMaps();

  // --- derived-list cache (no per-build allocations) ---
  // strips/banks/busRows/groups/sends (+_bankRanges) rebuild only after a
  // control-state mutation nulls them via [_invalidateDerived]. Cached lists
  // are unmodifiable snapshots: callers only read them (verified: no call
  // site sorts/adds/removes on these getters), so sharing one instance across
  // builds is safe and fail-fast if a future caller tries to mutate.
  @override
  Map<String, (int, int)>? _bankRangesCache;
  @override
  List<Strip>? _stripsCache;
  @override
  List<MixerBank>? _banksCache;
  @override
  List<MixerBusRow>? _busRowsCache;
  @override
  List<BridgeGroup>? _groupsCache;
  @override
  List<ChannelSendVm>? _sendsCache;

  // Drop every derived-list cache after any mutator affecting the cached getters.

  @override
  void _invalidateDerived() {
    _bankRangesCache = null;
    _stripsCache = null;
    _banksCache = null;
    _busRowsCache = null;
    _groupsCache = null;
    _sendsCache = null;
  }

  // Short UI leaves translate to canonical desk ids with HPF on band 0 and polarity for invert.

  static final RegExp _eqShortLeaf = RegExp(r'^eq(\d+)_([fg])$');

  static String deskLeaf(String leaf) {
    if (leaf == 'invert') return 'polarity';
    if (leaf == 'eq_hpf_f' || leaf == 'eq0_f') return 'hpf_freq';
    final m = _eqShortLeaf.firstMatch(leaf);
    if (m != null) return 'eq${m[1]}_${m[2] == 'f' ? 'freq' : 'gain'}';
    return leaf;
  }

  @override
  double _nowMs() => steadyNow().microsecondsSinceEpoch / 1000.0;

  @override
  void dispose() {
    PrefsService.instance.removeListener(_accessChanged);
    PrefsService.instance.removeListener(_soloPrefsChanged);
    _interruptScopedSends();
    _interruptFxEdits();
    _panMotions.clear();
    _sendNotice.dispose();
    _disposeFeedbackEq();
    _disposeGain();
    _interruptDestinationEdits(
      'The connection was lost. Check the mixer.',
    );
    _libraryDisposed = true;
    _interruptAllLibrary('The connection was closed.');
    _stopNativeLibrary();
    _interruptRouteStep();
    _interruptLevelFades('The connection was closed.');
    _interruptInputLink();
    _interruptMixDraft(dispose: true);
    _interruptMixCopy();
    _disposeGainFaders();
    _interruptLayerAction();
    _interruptLocalGroups(dispose: true);
    _musicianTargets.dispose();
    _interruptMonitorGroup();
    _interruptSendTaps();
    _closeSceneFiles();
    _closePrepared();
    closeStoredLan();
    closeSetup();
    closeMixerName();
    _interruptForgetSavedMixers('The connection was closed.');
    _libraryRequests.clear();
    _libraryRecalls.clear();
    _presetDisposed = true;
    _invalidatePresetOperations('The connection was closed.');
    _interruptAssignmentEdit('The connection was closed.');
    _interruptSetting('The connection was closed.');
    _clearUndo();
    _undoName.dispose();
    _failNameEdits('The connection was closed.');
    _coalescer.clear();
    for (final note in <ChangeNotifier>[
      ..._meters,
      _masterMeter,
      ..._outputMeters.values,
      ..._controlGroupNotes.values,
      ..._faderNotes.values,
      ..._muteNotes.values,
      ..._channelMuteNotes.values,
      ..._panNotes.values,
      ..._soloNotes.values,
      ..._sendParamNotes.values,
      ..._eqNotes.values,
      ..._valueNotes.values,
      ..._mixerFaderNotes.values,
      _masterFaderNote,
      _masterMutedNote,
    ]) {
      note.dispose();
    }
    for (final t in _taps.values) {
      t.dispose();
    }
    for (final note in <ChangeNotifier>[
      ..._busMeters.values,
      _automixGain,
      ..._stripAutomixGains.values,
      ..._reductions.values,
      _dynamicsMeters,
      _levelDb,
      _spectrum,
      _audioSpectrum,
      _audioSpectrumPeaks,
      ..._controlReadyNotes.values,
    ]) {
      note.dispose();
    }
    super.dispose();
  }
}
