part of 'app_store.dart';

mixin _AppStoreMonitorPresets
    on _AppStoreContext, _AppStoreMixCopy, _AppStoreLibrary {
  static const _presets = MonitorPresetLibrary();
  SavedMonitorPreset? _reviewedPreset;

  @override
  bool monitorPresetsCurrent(MixCopyMenu menu) {
    if (!mixCopyCurrent(menu) ||
        menu.presetLayout == null ||
        menu.presetStereo == null ||
        libraryResetting ||
        _libraryDisposed) {
      return false;
    }
    final members = _mixMembers(menu.source);
    return members.isNotEmpty &&
        listEquals(members, menu.mixes[menu.source]) &&
        members.every(
          (key) =>
              _mixMemberAvailable(key) &&
              _sendStereoMode(_routes[key]?.destination) == menu.presetStereo &&
              _mixFieldsCurrent(key, menu.fields[key]),
        ) &&
        menu.participants.every(_mixMemberAvailable);
  }

  void _requirePresetMix(MixCopyMenu menu, {bool reading = false}) {
    if (!monitorPresetsCurrent(menu)) {
      throw const MixCopyException('Mix or access changed. Reopen presets.');
    }
    if (reading) _checkPresetControls(menu);
  }

  bool _fitsMix(MixCopyMenu menu, MonitorPreset preset) =>
      menu.presetStereo != null &&
      preset.matchesLayout(
        layout: menu.presetLayout!,
        stereo: menu.presetStereo!,
        width: menu.mixes[menu.source]!.length,
        strips: menu.participants,
        minDb: menu.minDb,
        maxDb: menu.maxDb,
        offDb: menu.offDb,
        panRange: menu.panRange,
      );

  Future<T> _localPreset<T>(Future<T> Function() action) async {
    try {
      return await action();
    } on FormatException {
      throw const MixCopyException('Could not read monitor presets.');
    } on StateError catch (error) {
      throw MixCopyException(error.message);
    }
  }

  @override
  Future<PresetList<SavedMonitorPreset>> monitorPresets(MixCopyMenu menu) async {
    _requirePresetMix(menu);
    final items = await _localPreset(_presets.load);
    _requirePresetMix(menu);
    return _matching(menu, items);
  }

  PresetList<SavedMonitorPreset> _matching(
    MixCopyMenu menu,
    List<SavedMonitorPreset> records,
  ) => presetsThatFit(
    records.reversed,
    fits: (item) => _fitsMix(menu, item.preset),
    sameMixer: (item) => item.preset.layout == menu.presetLayout,
  );

  bool _samePresetList(
    MixCopyMenu menu,
    List<SavedMonitorPreset> displayed,
    List<SavedMonitorPreset> all,
  ) {
    if (!_monitorForeground || !monitorPresetsCurrent(menu)) return false;
    final current = _matching(menu, all).fit;
    return current.length == displayed.length &&
        current.indexed.every((entry) => entry.$2.matches(displayed[entry.$1]));
  }

  SavedMonitorPreset _newMonitorPreset(String name, MonitorPreset preset) {
    final error = validateMonitorPresetName(name);
    if (error != null) throw MixCopyException(error);
    final random = math.Random.secure();
    return SavedMonitorPreset(
      id: base64Url.encode(List.generate(16, (_) => random.nextInt(256))),
      name: name,
      preset: preset,
    );
  }

  // Only the provider's declared input pairs may share a level. Whether
  // the pair is actually linked is verified at recall, never on import.
  bool _supportedPresetGroups(MonitorPreset preset) {
    final strips = {for (final strip in engine.strips) strip.ch: strip.key};
    final pairs = [
      for (final pair in engine.stereoPairs)
        [for (final ch in pair) strips[ch]],
    ];
    return preset.rows.every(
      (row) =>
          row.levelMembers.length == 1 ||
          pairs.any((pair) => listEquals(pair, row.levelMembers)),
    );
  }

  void _requireCompatibleFile(MixCopyMenu menu, MonitorPresetFile file) {
    _requirePresetMix(menu);
    if (!_fitsMix(menu, file.preset) || !_supportedPresetGroups(file.preset)) {
      throw const MixCopyException('Different monitor layout.');
    }
  }

  @override
  Future<MonitorPresetFile?> pickMonitorPreset(MixCopyMenu menu) async {
    _requirePresetMix(menu);
    final file = await _localPreset(_presets.pickFile);
    if (file != null) _requireCompatibleFile(menu, file);
    return file;
  }

  @override
  Future<void> importMonitorPreset(
    MixCopyMenu menu,
    List<SavedMonitorPreset> displayed,
    MonitorPresetFile file,
    String name,
  ) async {
    _requireCompatibleFile(menu, file);
    final saved = _newMonitorPreset(name, file.preset);
    await _localPreset(
      () => _presets.save(
        saved,
        current: (all) =>
            _samePresetList(menu, displayed, all) &&
            _supportedPresetGroups(saved.preset),
      ),
    );
  }

  @override
  Future<void> exportMonitorPreset(
    MixCopyMenu menu,
    List<SavedMonitorPreset> displayed,
    SavedMonitorPreset item,
  ) async {
    _requirePresetMix(menu);
    if (!displayed.contains(item) || !_fitsMix(menu, item.preset)) {
      throw const MixCopyException('Presets changed. Open again.');
    }
    await _localPreset(
      () => _presets.exportFile(
        item,
        (all) => _samePresetList(menu, displayed, all),
      ),
    );
  }

  Future<void> _requireSaved(MixCopyMenu menu, SavedMonitorPreset item) async {
    final current = (await monitorPresets(menu)).fit
        .where((entry) => entry.id == item.id)
        .singleOrNull;
    if (!item.matches(current)) {
      throw const MixCopyException('Preset changed. Open it again.');
    }
  }

  @override
  Future<void> saveMonitorPreset(MixCopyMenu menu, String name) async {
    final error = validateMonitorPresetName(name);
    if (error != null) throw MixCopyException(error);
    _requirePresetMix(menu, reading: true);
    clearMixPreview(menu);
    final result = await _requestMix(
      _copyOwner!,
      'capture_preset',
      destination: menu.source,
    );
    _requirePresetMix(menu, reading: true);
    if (result['status'] != 'captured') {
      throw MixCopyException(
        result['message'] is String
            ? plainMessage(result['message'] as String)
            : 'Could not read this mix.',
      );
    }
    const invalid = MixCopyException('The mix was not read completely. Try again.');
    final target = result['destination'];
    if (target is! Map ||
        target['key'] != menu.source ||
        target['stereo'] != menu.presetStereo ||
        target['members'] is! List ||
        !listEquals<Object?>(target['members'], menu.mixes[menu.source])) {
      throw invalid;
    }
    final MonitorPreset preset;
    try {
      preset = MonitorPreset.fromJson(result['preset']);
    } on FormatException {
      throw invalid;
    }
    if (!_fitsMix(menu, preset)) {
      throw invalid;
    }
    final saved = _newMonitorPreset(name, preset);
    await _localPreset(() => _presets.save(saved));
  }

  @override
  Future<void> renameMonitorPreset(
    MixCopyMenu menu,
    SavedMonitorPreset item,
    String name,
  ) async {
    await _requireSaved(menu, item);
    _requirePresetMix(menu);
    await _localPreset(() => _presets.rename(item, name));
  }

  @override
  Future<void> deleteMonitorPreset(
    MixCopyMenu menu,
    SavedMonitorPreset item,
  ) async {
    await _requireSaved(menu, item);
    _requirePresetMix(menu);
    await _localPreset(() => _presets.delete(item));
  }

  @override
  Future<MixCopyPreview> previewMonitorPreset(
    MixCopyMenu menu,
    SavedMonitorPreset item,
  ) async {
    final revision = _beginMixReview(menu);
    await _requireSaved(menu, item);
    _checkMixRead(revision);
    _requirePresetMix(menu, reading: true);
    final deadline = _monitorReviewDeadline;
    final result = await _requestMix(
      _copyOwner!,
      'preview_preset',
      destination: menu.source,
      preset: item.preset.toJson(),
    );
    _checkMixRead(revision);
    _requirePresetMix(menu, reading: true);
    if (result['status'] != 'preview') {
      throw MixCopyException(
        result['message'] is String
            ? plainMessage(result['message'] as String)
            : 'Could not review this mix.',
      );
    }
    final preview = MixCopyPreview.parse(
      menu,
      menu.source,
      result,
      strips: menu.participants,
      label: _mixStripLabel,
      presetStereo: item.preset.stereo,
    );
    if (!item.preset.matchesPreview(preview)) {
      throw const MixCopyException('Mix and preset do not match.');
    }
    // A rename, deletion or reset can finish during the desk round trip.
    await _requireSaved(menu, item);
    _checkMixRead(revision);
    _requirePresetMix(menu, reading: true);
    final review = _rememberMixPreview(preview, result, deadline);
    if (review.changes > 0) _reviewedPreset = item;
    return review;
  }

  @override
  void clearMixPreview(MixCopyMenu menu) {
    if (identical(_copyMenu, menu)) _reviewedPreset = null;
    super.clearMixPreview(menu);
  }

  @override
  Future<void> applyMixCopy(MixCopyPreview preview) async {
    if (!preview.isPreset) return super.applyMixCopy(preview);
    final item = _reviewedPreset;
    if (item == null || !mixPreviewCurrent(preview)) {
      throw const MixCopyException('Review expired.');
    }
    try {
      // The normal apply still revalidates this exact preview, token,
      // deadline and controls after the asynchronous storage check.
      await _localPreset(
        () => _presets.whileSaved(item, () => super.applyMixCopy(preview)),
      );
    } on MixCopyException {
      if (identical(_copyPreview, preview)) clearMixPreview(preview.menu);
      rethrow;
    }
  }

  @override
  void stopMixCopy(MixCopyPreview preview) {
    // Stop during the local read must disarm the permit before dispatch.
    if (preview.isPreset && identical(_copyPreview, preview)) {
      clearMixPreview(preview.menu);
      return;
    }
    super.stopMixCopy(preview);
  }

  Future<void> clearMonitorPresets() => _presets.clear();
}
