part of 'recorder.dart';

typedef _ReviewedTake = ({
  RecorderStore store,
  int epoch,
  String id,
  String identity,
  Object? interfaceId,
  String? preview,
});

/// Persist a comparison token, never the mixer address, raw show identity or
/// recording manifest. Matching hints cannot establish physical identity.
String _linkToken(Object data) => sha256.convert(utf8.encode(jsonEncode(data))).toString();

class _SnapshotList {
  final NativeLibraryVm view;
  final NativeEndpoint endpoint;
  final _ReviewedTake take;
  final bool Function() current;

  const _SnapshotList(this.view, this.endpoint, this.take, this.current);

  Iterable<Map<String, dynamic>> get slots => view.slots.where((slot) {
    final name = slot['name'];
    return name is String &&
        name.trim().isNotEmpty &&
        slot['write_warning'] == null &&
        slot['needs_review'] == null &&
        (view.guard['scope_fields'] == null && slot['scope'] == null || view.hasScope(slot));
  });

  String get mixer => [
    if (endpoint.name.isNotEmpty) endpoint.name else view.label,
    if (endpoint.address.isNotEmpty) endpoint.address,
  ].join(' · ');

  String identity(Map<String, dynamic> slot) => _linkToken([
    take.identity,
    endpoint.driver,
    endpoint.address,
    endpoint.model,
    endpoint.name,
    view.authority,
    view.guard['provider'],
    view.guard['show_identity'],
    view.guard['scope_fields'],
    slot,
  ]);
}

extension _SnapshotPlayback on _RecorderPageState {
  _ReviewedTake? _reviewedTake(String id) {
    if (!mounted ||
        !store.canOperate ||
        !store.connected ||
        store.pending ||
        store.state['input_mode'] != 'live' ||
        store.state['transport'] != 'stopped') {
      return null;
    }
    final take = store.takes.where((t) => t['id'] == id).singleOrNull;
    if (take == null || take['complete'] != true) return null;
    return (
      store: store,
      epoch: store.playbackEpoch,
      id: id,
      interfaceId: store.state['selected_device_id'],
      preview: _previewTakeId,
      identity: _linkToken([
        id,
        take['manifest'],
        take['sample_rate'],
        take['duration_frames'],
        recorderChannelCount(take),
      ]),
    );
  }

  Future<_SnapshotList?> _readSnapshots(_ReviewedTake take) async {
    final native = widget.nativeStore;
    final endpoint = native.nativeEndpoint;
    bool ready() =>
        _reviewedTake(take.id) == take &&
        identical(native, widget.nativeStore) &&
        store.canAdminRemote &&
        native.nativeEndpoint == endpoint &&
        native.nativeWritable &&
        !native.nativeBusy;
    if (endpoint == null || !ready()) return null;
    Future<NativeLibraryVm?> read(String op) async {
      final result = await native.nativeAction({'op': op}, native.nativeContext);
      if (result != NativeActionResult.confirmed || !ready()) return null;
      final view = native.nativeLibrary;
      return view?.connected == true ? view : null;
    }

    // Inspect only describes the provider cache. An explicitly read-only
    // refresh can query the desk here. Show downloads remain in Scenes.
    final initial = await read('inspect');
    if (initial == null || !ready()) return null;
    final view = initial.readOnlyRefresh ? await read('refresh') : initial;
    if (view == null ||
        !ready() ||
        !view.supports('recall') ||
        view.guard['generation'] != initial.guard['generation'] ||
        view.guard['provider'] != initial.guard['provider'] ||
        view.authority != initial.authority ||
        view.authority == 'mixer' && endpoint.address.isEmpty && endpoint.name.isEmpty) {
      return null;
    }
    final captured = native.nativeContext;
    return _SnapshotList(
      view,
      endpoint,
      take,
      () => ready() && native.nativeLibrary == view && native.nativeContext == captured,
    );
  }

  Future<({Map<String, dynamic> link, bool Function() current})?> _pickSnapshot(
    String id,
  ) async {
    if (!store.canAdminRemote || !widget.nativeStore.nativeWritable) {
      _fail('Snapshots work on the recorder computer with a connected mixer.');
      return null;
    }
    final take = _reviewedTake(id);
    final list = take == null ? null : await _readSnapshots(take);
    if (!mounted) return null;
    if (list == null || !list.current()) {
      _fail('Mixer snapshots unavailable. Check Scenes.');
      return null;
    }
    final choices = list.slots.toList();
    if (choices.isEmpty) {
      _fail('No named snapshots. Check Scenes.');
      return null;
    }
    final slot = await showConsoleSelection<Map<String, dynamic>>(
      context,
      title: 'Link mixer snapshot',
      message: list.mixer,
      options: [
        for (final item in choices)
          ConsoleSelectionOption(
            label: 'Slot ${item['slot']}, ${item['name']}',
            value: item,
          ),
      ],
    );
    if (slot == null || !mounted) return null;
    if (!list.current()) {
      _fail('Mixer or take changed. Choose again.');
      return null;
    }
    return (
      link: <String, dynamic>{
        'slot': slot['slot'],
        'name': slot['name'],
        'identity': list.identity(slot),
      },
      current: list.current,
    );
  }

  /// Returns true only when the mixer confirmed the recall or the operator
  /// checked an unconfirmed one.
  Future<bool> _offerSnapshotRecall(String id) async {
    final loaded = await _linksLoaded;
    if (!mounted) return false;
    final take = _reviewedTake(id);
    if (take == null) return false;
    final native = widget.nativeStore;
    final endpoint = native.nativeEndpoint;
    bool unchanged() =>
        _reviewedTake(id) == take &&
        identical(widget.nativeStore, native) &&
        native.nativeEndpoint == endpoint;

    final link = _snapshotLinks[id];
    if (!loaded || link is! Map || link['identity'] is! String) {
      _fail('Link the snapshot to this take again.');
      return false;
    }
    final list = await _readSnapshots(take);
    if (!mounted || !unchanged()) return false;
    if (list == null) {
      _fail('Mixer snapshots unavailable. Check Scenes.');
      return false;
    }
    final slot = list.slots
        .where(
          (s) =>
              s['slot'] == link['slot'] &&
              s['name'] == link['name'] &&
              list.identity(s) == link['identity'],
        )
        .singleOrNull;
    if (slot == null) {
      _fail('Mixer, take or snapshot changed. Link the snapshot again.');
      return false;
    }
    if (!list.current()) return false;
    final captured = native.nativeContext;
    final policy = nativeLibraryPolicy(list.view.guard['provider']);
    final scope = list.view.scopeSummary(slot);
    final recall = await showConsoleConfirmation(
      context,
      title: 'Recall slot ${slot['slot']}, “${slot['name']}”?',
      message: [
        'Verify ${list.mixer}',
        ?scope,
        policy.recallDescription,
      ].join('\n'),
      confirmLabel: 'Recall',
      danger: true,
    );
    if (!recall || !mounted || !unchanged()) return false;
    if (!list.current() || _snapshotLinks[id] != link) {
      _fail('The snapshot changed. Try again.');
      return false;
    }
    // The only dispatch. A readback or acknowledgement never replays a recall.
    final result = await native.nativeAction({
      'op': 'recall',
      'slot': slot['slot'],
    }, captured);
    if (!mounted ||
        !unchanged() ||
        !native.nativeWritable ||
        native.nativeBusy ||
        result == NativeActionResult.interrupted) {
      _fail('Recall interrupted. Check the mixer.');
      return false;
    }
    if (result == NativeActionResult.confirmed) return true;
    if (result == NativeActionResult.rejected) {
      _fail('The mixer did not recall the snapshot.');
      return false;
    }
    final after = native.nativeContext;
    final checked = await showConsoleConfirmation(
      context,
      title: 'Recall unconfirmed',
      message:
          'It may have taken effect. Check levels and routing on the mixer.',
      confirmLabel: 'Checked mixer',
    );
    return checked &&
        unchanged() &&
        native.nativeWritable &&
        !native.nativeBusy &&
        native.nativeContext == after;
  }
}
