import 'dart:io' show File, Platform;
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/painting.dart' show Rect;
import 'package:flutter/widgets.dart' show WidgetsBinding;
import 'package:path_provider/path_provider.dart';
import 'package:share_plus/share_plus.dart';

import '../core/file_dialog.dart';
import '../core/layout_file_store.dart';
import '../mixer/controller.dart';
import '../mixer/custom_buttons.dart';
import '../mixer/layout_file.dart';
import '../mixer/layout_setups.dart';
import '../mixer/mixer_layers.dart';
import '../mixer/mixer_setup.dart';
import '../mixer/start_layout.dart';
import '../settings/prefs.dart';

/// Layout files over the system's own file and share dialogs.
class ShellLayoutFileStore implements LayoutFileStore {
  final MixerController _mixer;
  ShellLayoutFileStore(this._mixer);

  static const _fileName = 'OpenFader layout.json';
  PrefsService get _prefs => PrefsService.instance;

  @override
  String? get unavailable => !_mixer.connected
      ? 'Open a mixer first'
      : _mixer.edit.active
      ? 'Finish editing the layout first'
      : null;

  @override
  bool get hasPrevious => _prefs.hasPreviousLayout(_mixer.mixerScope);

  @override
  bool get canShare =>
      !kIsWeb && (Platform.isAndroid || Platform.isIOS || Platform.isMacOS);

  void _check() {
    if (unavailable case final reason?) throw StateError('$reason.');
  }

  Uint8List _bytes() {
    _check();
    return _prefs.layoutFile(_mixer.mixerScope).encode();
  }

  @override
  Future<bool> save() async {
    final bytes = _bytes();
    final path = await saveDialog(
      () => FilePicker.saveFile(
        dialogTitle: 'Save layout',
        fileName: _fileName,
        mimeType: 'application/json',
        bytes: bytes,
      ),
    );
    return path != null;
  }

  @override
  Future<bool> share() async {
    final bytes = _bytes();
    final folder = await getTemporaryDirectory();
    final file = File('${folder.path}/$_fileName');
    await file.writeAsBytes(bytes);
    // A tablet needs a place on screen for the sheet to point at.
    final view = WidgetsBinding.instance.platformDispatcher.views.first;
    final size = view.physicalSize / view.devicePixelRatio;
    final result = await SharePlus.instance.share(
      ShareParams(
        files: [XFile(file.path, mimeType: 'application/json')],
        sharePositionOrigin: Rect.fromLTWH(
          size.width / 2,
          size.height / 2,
          1,
          1,
        ),
      ),
    );
    return result.status == ShareResultStatus.success;
  }

  @override
  Future<PickedLayout?> pick() async {
    _check();
    // Some phones do not know the type of the file, so any file can be
    // chosen and is checked here.
    final file = await openDialog(
      () => FilePicker.pickFile(dialogTitle: 'Open layout'),
    );
    if (file == null) return null;
    final buffer = BytesBuilder();
    await for (final chunk in file.readAsByteStream()) {
      if (buffer.length + chunk.length > LayoutFile.maxBytes) {
        throw StateError('Choose an OpenFader layout file.');
      }
      buffer.add(chunk);
    }
    return (name: file.name, file: LayoutFile.parse(buffer.takeBytes()));
  }

  @override
  Future<String> open(LayoutFile file) async {
    _check();
    final fit = _fit(file.setup);
    await _prefs.openLayout(
      LayoutFile(fit.setup, appearance: file.appearance, accent: file.accent),
      _mixer.mixerScope,
    );
    String count(int n, String one, String many) => '$n ${n == 1 ? one : many}';
    final left = [
      if (fit.strips > 0) count(fit.strips, 'strip', 'strips'),
      if (fit.buttons > 0) count(fit.buttons, 'button', 'buttons'),
    ];
    return left.isEmpty
        ? 'Layout opened'
        : 'Layout opened. ${left.join(' and ')} left out: not on this mixer.';
  }

  @override
  Future<void> startFrom(StartLayout start) async {
    _check();
    await _prefs.openLayout(start.file, _mixer.mixerScope);
  }

  @override
  Future<void> goBack() {
    if (_mixer.edit.active) {
      throw StateError('Finish editing the layout first.');
    }
    return _prefs.restorePreviousLayout(_mixer.mixerScope);
  }

  @override
  List<LayoutSetup> get setups => _prefs.layoutSetups(_mixer.mixerScope);

  @override
  String get setup => _prefs.layoutSetup(_mixer.mixerScope);

  @override
  Future<void> useSetup(LayoutSetup setup) async {
    _check();
    await _prefs.useLayoutSetup(_mixer.mixerScope, setup.id);
  }

  @override
  Future<void> addSetup(String name) async {
    _check();
    await _prefs.addLayoutSetup(_mixer.mixerScope, name);
  }

  @override
  Future<void> renameSetup(LayoutSetup setup, String name) async {
    _check();
    await _prefs.renameLayoutSetup(_mixer.mixerScope, setup.id, name);
  }

  @override
  Future<void> deleteSetup(LayoutSetup setup) async {
    _check();
    await _prefs.deleteLayoutSetup(_mixer.mixerScope, setup.id);
  }

  @override
  List<LayoutSetup> get backupSetups =>
      _prefs.fullLayoutSetups(_mixer.mixerScope);

  @override
  Future<void> addSetups(List<LayoutSetup> setups) async {
    _check();
    await _prefs.addLayouts(_mixer.mixerScope, [
      for (final setup in setups)
        LayoutSetup(
          setup.id,
          setup.name,
          LayoutFile(_fit(setup.file!.setup).setup),
        ),
    ]);
  }

  @override
  List<LayoutBackup> get backups => _prefs.layoutBackups(_mixer.mixerScope);

  /// Takes out the strips and buttons for what this mixer does not have.
  ({MixerSetup setup, int strips, int buttons}) _fit(MixerSetup setup) {
    final store = _mixer.store;
    final known = {for (final strip in store.engine.strips) strip.key};
    final mixes = {for (final row in store.busRows) row.id};
    final others = _mixer.buttonTargets?.targets ?? const <ButtonTarget>[];
    // What cannot be told now stays. The button itself says what is wrong.
    bool has(ButtonAction action) => switch (action.kind) {
      ButtonKind.mute || ButtonKind.solo =>
        action.target == 'main' || known.contains(action.target),
      ButtonKind.muteGroup =>
        (int.tryParse(action.target) ?? -1) < _mixer.muteGroupCount,
      ButtonKind.mix => mixes.contains(action.target),
      ButtonKind.effect || ButtonKind.tap =>
        !others.any((target) => target.kind == ButtonKind.effect) ||
            others.any(
              (target) =>
                  target.kind == action.kind && target.key == action.target,
            ),
      ButtonKind.page ||
      ButtonKind.scene ||
      ButtonKind.sceneStep ||
      ButtonKind.snapshot ||
      ButtonKind.undo => true,
    };
    final strips = <String>{};
    var buttons = 0;
    List<CustomButton> kept(List<CustomButton> all) {
      final fit = [
        for (final button in all)
          if (has(button.action)) button,
      ];
      buttons += all.length - fit.length;
      return fit;
    }

    MixerLayer page(MixerLayer page) {
      final keys = <String>[];
      for (final key in page.channelKeys) {
        key == 'main' || isSpace(key) || known.contains(key)
            ? keys.add(key)
            : strips.add(key);
      }
      final fit = {
        for (final MapEntry(:key, :value) in page.buttons.entries)
          if (key == pageButtons || key == 'main' || known.contains(key))
            if (kept(value) case final fit when fit.isNotEmpty) key: fit,
      };
      // A page for every mixer keeps what the other ones may have.
      return page.scope == null
          ? page
          : page.copyWith(channelKeys: keys, buttons: fit);
    }

    final fit = setup.copyWith(
      pages: [for (final entry in setup.pages) page(entry)],
      surfaces: {
        for (final MapEntry(:key, :value) in setup.surfaces.entries)
          key: value.copyWith(buttons: kept(value.buttons)),
      },
    );
    return (setup: fit, strips: strips.length, buttons: buttons);
  }
}
