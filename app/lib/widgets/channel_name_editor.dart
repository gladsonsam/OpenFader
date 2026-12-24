import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/semantics.dart';

import '../core/plain_error.dart';
import '../core/channel_clipboard.dart';
import '../core/channel_name.dart';
import '../core/channel_preset_store.dart' show ChannelPresetStore;
import '../core/file_dialog.dart';
import '../core/plain_key.dart';
import '../core/processor_presets.dart';
import '../ui/console.dart';
import 'channel_preset_library.dart';
import 'channel_symbol.dart';

String _identityLabel(ChannelNameTarget target) => target.label ?? plainKey(target.key);

String _pairLabel(Iterable<ChannelNameTarget> pair) =>
    pair.map((t) => t.compactLabel ?? _identityLabel(t)).join(' + ');

Color _hue(ChannelColorChoice c, ConsolePalette p) =>
    c.rgb == null ? p.well : Color(0xff000000 | c.rgb!);

Color _colorFill(ChannelColorChoice c, ConsolePalette p) =>
    c.inverted ? p.inkOn(_hue(c, p)) : _hue(c, p);

Widget? _colorGlyph(ChannelColorChoice c, ConsolePalette p, double size) =>
    c.inverted
        ? Icon(Icons.text_fields, color: _hue(c, p), size: size * .65)
        : c.rgb == null
            ? Icon(Icons.palette_outlined,
                size: AppDesign.iconSize, color: p.mutedText)
            : null;

/// A color of the mixer as a small square.
class ChannelColorChip extends StatelessWidget {
  final ChannelColorChoice color;
  final double size;
  const ChannelColorChip(this.color,
      {super.key, this.size = AppDesign.iconSize});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Container(
        width: size,
        height: size,
        decoration: BoxDecoration(
            color: _colorFill(color, p),
            borderRadius: BorderRadius.circular(AppDesign.spaceXs),
            border: Border.all(color: p.line)),
        child: _colorGlyph(color, p, size));
  }
}

/// Says that an own name or color ended the link of a strip to its source.
void showSourceNameEnded(BuildContext context, ChannelNameStore store,
        ChannelNameTarget target) =>
    showConsoleNotice(
        context,
        ConsoleNotice(
            '${_identityLabel(target)} no longer follows its source.',
            icon: Icons.link_off,
            action: store.canFollowSourceName(target) ? 'Undo' : null,
            onAction: store.canFollowSourceName(target)
                ? () => store.followSourceName(target, true)
                : null));

/// Whether taps on the mute of the strip are kept off.
typedef MuteLock = ({bool Function() locked, Future<void> Function() toggle});

Future<void> showChannelNameEditor(
    BuildContext context, ChannelNameStore store, ChannelNameTarget target,
    {Rect? anchorBounds,
    bool icons = false,
    bool colors = false,
    VoidCallback? onOpen,
    VoidCallback? onChoose,
    VoidCallback? onAllNames,
    MuteLock? muteLock}) {
  final processing = store is ChannelClipboardStore
      ? (store as ChannelClipboardStore).captureChannelProcessingTarget(target)
      : null;
  final presets = store is InputProcessorPresetStore
      ? <ProcessorPresetTarget>[
          for (final kind in [
            ProcessorPresetKind.eq,
            ProcessorPresetKind.gate,
            ProcessorPresetKind.compressor,
          ])
            ?(store as InputProcessorPresetStore).captureChannelPresetTarget(
              kind,
              target.channel,
              session: target.session,
              key: target.key,
              accessEpoch: target.accessEpoch,
            ),
        ]
      : <ProcessorPresetTarget>[];
  return showAnchoredPopover<void>(label: 'Channel', 
    context,
    (_) => _NameEditor(
        store: store, target: target, presets: presets, processing: processing, icons: icons,
        colors: colors,
        onOpen: onOpen, onChoose: onChoose, onAllNames: onAllNames,
        muteLock: muteLock),
    anchorBounds: anchorBounds,
  );
}

enum _ChannelPage {
  overview,
  color,
  icon,
  assign,
  more,
  presets,
  channelPresets,
  library,
  preset,
  presetName,
  info,
  confirm,
}

class _NameEditor extends StatefulWidget {
  final ChannelNameStore store;

  /// Opened for this alone. One tap then changes it and closes.
  final bool icons, colors;

  /// Opens the EQ and dynamics of this channel, where they are not shown yet.
  final VoidCallback? onOpen;

  /// Starts to choose several channels with this one.
  final VoidCallback? onChoose;

  /// Leads to the names of all channels.
  final VoidCallback? onAllNames;
  final ChannelNameTarget target;
  final List<ProcessorPresetTarget> presets;
  final ChannelProcessingTarget? processing;
  final MuteLock? muteLock;
  const _NameEditor({
    required this.store,
    this.onOpen,
    this.onChoose,
    this.onAllNames,
    this.muteLock,
    required this.icons,
    required this.colors,
    required this.target,
    required this.presets,
    required this.processing,
  });
  @override
  State<_NameEditor> createState() => _NameEditorState();
}

/// One route, one captured identity and one operation owner. Internal pages
/// never substitute a target or create another overlay.
class _NameEditorState extends State<_NameEditor> {
  late final _text = TextEditingController(text: widget.target.name);
  final _presetName = TextEditingController();
  late final _history = <_ChannelPage>[
    widget.icons
        ? _ChannelPage.icon
        : widget.colors
        ? _ChannelPage.color
        : _ChannelPage.overview,
  ];

  @override
  void initState() {
    super.initState();
    if (widget.colors) _readColor();
    _sourceNameChanged();
    widget.store.addListener(_sourceNameChanged);
  }

  /// The switch stays in reach once it was on. The name in the field follows
  /// the mixer until somebody types.
  bool _followed = false;
  late String _shownName = widget.target.name ?? '';

  void _sourceNameChanged() {
    final store = widget.store;
    if (store.followsSourceName(widget.target) == true) _followed = true;
    if (!_followed || _pending) return;
    final now = store.captureNameTarget(widget.target.channel);
    final name = now?.name;
    if (now?.key != widget.target.key || name == null || name == _shownName) {
      return;
    }
    final untouched = _text.text == _shownName;
    _shownName = name;
    if (untouched) _text.text = name;
  }

  void _readColor() {
    _appearanceValue = widget.store.colorForChannel(widget.target);
    _colorContext = widget.store.channelEditContext(widget.target, 'color');
  }

  int _pageVersion = 0;
  String? _assignmentPendingId, _assignmentErrorId, _assignmentFailure;
  bool _pending = false, _clipboardActive = false;
  bool _statusError = false;
  String? _nameError, _status;
  String _infoTitle = '', _infoText = '';
  String _confirmTitle = '', _confirmText = '', _confirmAction = '';
  ChannelProcessingPaste? _processingReview;
  ChannelLinkReview? _linkReview;
  bool _readingPair = false;
  Completer<bool>? _confirmation;
  double? _appearanceValue;
  final _iconSearch = TextEditingController();
  bool _allIcons = false;
  ChannelIconSelection get _iconSelection => widget.store.iconForChannel(widget.target);
  ({Object context, bool paired})? _nameContext, _colorContext;
  ProcessorPresetTarget? _presetTarget;
  ProcessorPreset? _preset;
  bool _renamingPreset = false, _libraryLoaded = false;
  List<ProcessorPreset> _library = const [];
  GlobalKey<ChannelPresetPanelState>? _panel;

  /// How high the rows of the first page are. The pages behind them are as high
  /// as that one, so the title stays where it is.
  double? _rows;

  _ChannelPage get _page => _history.last;
  InputProcessorPresetStore get _presetStore =>
      widget.store as InputProcessorPresetStore;
  ChannelClipboardStore get _clipboardStore =>
      widget.store as ChannelClipboardStore;

  void _go(_ChannelPage page) {
    if (_pending) return;
    dropFieldFocus(context);
    setState(() {
      _status = null;
      _pageVersion++;
      _history.add(page);
    });
  }

  void _back() {
    if (_pending || _history.length == 1) return;
    if (_page == _ChannelPage.channelPresets &&
        _panel?.currentState?.back() == true) {
      return;
    }
    if (_page == _ChannelPage.confirm) {
      _resolveConfirmation(false);
      return;
    }
    dropFieldFocus(context);
    setState(() {
      _popPage();
      _status = null;
    });
  }

  void _popPage() {
    _pageVersion++;
    _history.removeLast();
  }

  void _message(String message, {bool error = false}) {
    if (!mounted) return;
    setState(() {
      _status = message;
      _statusError = error;
    });
  }

  /// Shows [error] when set, otherwise [success].
  void _report(String? error, String success) =>
      _message(error ?? success, error: error != null);

  Future<void> _run(Future<void> Function() action) async {
    if (_pending) return;
    setState(() {
      _pending = true;
      _status = null;
    });
    try {
      await action();
    } catch (error) {
      _message(plainError(error), error: true);
    } finally {
      if (mounted) setState(() => _pending = false);
    }
  }

  Future<bool> _confirm(String title, String message, String action,
      {ChannelProcessingPaste? review, ChannelLinkReview? pair}) {
    if (_confirmation != null) return Future.value(false);
    _confirmTitle = title;
    _processingReview = review;
    _linkReview = pair;
    _confirmText = message;
    _confirmAction = action;
    final completion = Completer<bool>();
    _confirmation = completion;
    _go(_ChannelPage.confirm);
    return completion.future;
  }

  void _resolveConfirmation(bool confirmed) {
    final completion = _confirmation;
    if (completion == null || _pending) return;
    setState(() {
      _confirmation = null;
      _popPage();
    });
    completion.complete(confirmed);
  }

  void _info(String title, String message) {
    _infoTitle = title;
    _infoText = message;
    _go(_ChannelPage.info);
  }

  @override
  void dispose() {
    widget.store.removeListener(_sourceNameChanged);
    if (_clipboardActive) _clipboardStore.cancelChannelProcessing();
    _confirmation?.complete(false);
    _text.dispose();
    _presetName.dispose();
    _iconSearch.dispose();
    super.dispose();
  }

  void _nameChanged() => setState(() {
        _nameContext ??= widget.store.channelEditContext(widget.target, 'name');
        _nameError = null;
      });

  String? get _nameUnavailable {
    final target = widget.target;
    if (_nameContext != null &&
        _nameContext != widget.store.channelEditContext(target, 'name')) {
      return 'Strip changed. Reopen this editor.';
    }
    return widget.store.nameEditError(target);
  }

  bool get _nameTouched => _text.text != _shownName;

  bool get _canRename =>
      !_pending &&
      _nameTouched &&
      _nameUnavailable == null &&
      (widget.store.nameByteLimit == null ||
          utf8.encode(_text.text).length <= widget.store.nameByteLimit!);

  Future<void> _rename({VoidCallback? then}) => _run(() async {
        final unavailable = _nameUnavailable;
        if (unavailable != null) {
          setState(() => _nameError = unavailable);
          return;
        }
        final followed = widget.store.followsSourceName(widget.target) == true;
        final error =
            await widget.store.renameChannel(widget.target, _text.text);
        if (!mounted) return;
        if (error == null) {
          if (followed) {
            showSourceNameEnded(context, widget.store, widget.target);
          }
          Navigator.pop(context);
          then?.call();
        } else {
          setState(() => _nameError = error);
        }
      });

  void _appearance(bool icons) {
    if (icons) {
      _iconSearch.clear();
      _allIcons = false;
    } else {
      _readColor();
    }
    _go(icons ? _ChannelPage.icon : _ChannelPage.color);
  }

  Future<void> _applyAppearance() => _run(() async {
        final value = _appearanceValue;
        if (value == null) return;
        void done() {
          if (widget.colors) {
            Navigator.pop(context);
          } else {
            setState(_popPage);
          }
        }

        final reason = _appearanceError;
        if (reason != null) {
          _message(reason, error: true);
          return;
        }
        if (value == widget.store.colorForChannel(widget.target)) {
          done();
          return;
        }
        final followed = widget.store.followsSourceName(widget.target) == true;
        final error = await widget.store.colorChannel(widget.target, value);
        if (!mounted) return;
        if (error == null && followed) {
          showSourceNameEnded(context, widget.store, widget.target);
        }
        if (error != null) {
          _readColor();
          _message(error, error: true);
        } else {
          done();
        }
      });

  Future<void> _saveIcon(ChannelIconSelection selection) async {
    final result = await widget.store.iconChannel(widget.target, selection);
    if (!mounted) return;
    if (!result.saved) {
      _message(result.message, error: true);
    } else if (widget.icons) {
      Navigator.pop(context);
    } else {
      setState(() {
        _popPage();
      });
    }
  }

  Future<void> _sendIcon(ChannelIconSelection selection) => _run(() async {
    final result = await widget.store.iconChannel(widget.target, selection, syncNative: true);
    _message(result.message, error: result.native != ChannelIconNativeOutcome.accepted);
  });

  Future<void> _importIcon() => _run(() async {
        final file = await openDialog(() => FilePicker.pickFile(
            type: FileType.custom,
            allowedExtensions: const ['png', 'jpg', 'jpeg', 'webp']));
        if (file == null || !mounted) return;
        const limit = 8 * 1024 * 1024;
        if ((await file.length() ?? 0) > limit) {
          throw StateError('Choose an image smaller than 8 MB.');
        }
        final bytes = BytesBuilder(copy: false);
        await for (final chunk in file.readAsByteStream()) {
          if (bytes.length + chunk.length > limit) {
            throw StateError('Choose an image smaller than 8 MB.');
          }
          bytes.add(chunk);
        }
        final selection = await widget.store
            .importChannelIcon(widget.target, bytes.takeBytes());
        if (!mounted) return;
        await _saveIcon(selection);
      });

  Future<void> _removeImportedIcon(ChannelIconSelection selection) async {
    if (_pending || widget.store.iconEditError(widget.target) != null) return;
    if (!await _confirm(
        'Remove image?',
        'Remove this image from this device? Images used by saved channel icons are kept.',
        'Remove')) {
      return;
    }
    await _run(() async {
      await widget.store.removeUnusedChannelIcon(widget.target, selection);
      if (!mounted) return;
      _message('Image removed.');
    });
  }

  Future<void> _assign(String id, bool value, bool expected) async {
    if (_pending) return;
    setState(() {
      _assignmentPendingId = id;
      _assignmentErrorId = null;
      _assignmentFailure = null;
      _statusError = false;
    });
    await _run(() async {
      final result = await widget.store
          .assignChannel(widget.target, id, value, expected: expected);
      _report(result.error,
          'Assignment matches your choice. Mixer confirmation is unavailable.');
    });
    if (mounted) {
      setState(() {
        _assignmentPendingId = null;
        if (_statusError) {
          _assignmentErrorId = id;
          _assignmentFailure = _status;
        }
      });
    }
  }

  Future<void> _link(bool linked) async {
    final store = widget.store;
    final target = widget.target;
    final original = store.linkedForChannel(target);
    if (_pending || original == null || original == linked) return;
    final action = linked ? 'Link' : 'Unlink';
    if (store.reviewsInputLinks) {
      ChannelLinkReview? result;
      _readingPair = true;
      await _run(() async {
        result = await store.previewLink(target, linked);
      });
      _readingPair = false;
      final pair = result;
      if (pair == null) return;
      try {
        if (!mounted ||
            !await _confirm('$action ${_pairLabel(pair.members)}?', '', action,
                pair: pair) ||
            !mounted) {
          return;
        }
        await _run(() async {
          final error = await store.applyLink(pair);
          if (error != null) _message(error, error: true);
        });
      } finally {
        store.discardLinkReview(pair);
      }
      return;
    }
    if (!await _confirm(
            '$action channels?',
            linked ? 'Levels and processing may change.' : 'Separate the pair.',
            action) ||
        !mounted) {
      return;
    }
    if (widget.store.linkedForChannel(widget.target) != original) {
      _message('Link state changed. Review and try again.', error: true);
      return;
    }
    await _run(() async {
      final error = await widget.store.linkChannel(widget.target, linked);
      _report(error, 'Link change sent to mixer');
    });
  }

  void _clipboardInfo() {
    _info('Processing', '$channelProcessingScope\n\n$channelProcessingExclusions');
  }

  Future<void> _copyProcessing() async {
    if (_pending) return;
    _clipboardActive = true;
    try {
      await _run(() async {
        final error =
            await _clipboardStore.copyChannelProcessing(widget.processing!);
        _report(error, 'Channel settings copied.');
      });
    } finally {
      if (mounted) setState(() => _clipboardActive = false);
    }
  }

  Future<void> _pasteProcessing() async {
    if (_pending || _clipboardActive) return;
    setState(() {
      _clipboardActive = true;
      _pending = true;
      _status = null;
    });
    try {
      final proposal = await _clipboardStore
          .prepareChannelProcessingPaste(widget.processing!);
      if (!mounted) return;
      setState(() => _pending = false);
      if (proposal.settings == 0) {
        _message(proposal.status);
        return;
      }
      if (!await _confirm('Paste processing?', '', 'Paste', review: proposal) ||
          !mounted) {
        return;
      }
      await _run(() async {
        final result = await _clipboardStore.pasteChannelProcessing(proposal);
        _message(result.error ?? proposal.status, error: !result.ok);
      });
    } catch (error) {
      _message(plainError(error), error: true);
    } finally {
      if (mounted) {
        setState(() {
          _pending = false;
          _clipboardActive = false;
        });
      }
    }
  }

  Future<void> _openLibrary(ProcessorPresetTarget target) async {
    _presetTarget = target;
    _library = const [];
    _libraryLoaded = false;
    _go(_ChannelPage.library);
    if (_presetStore.presetTargetError(target) != null) return;
    await _run(_reloadLibrary);
  }

  Future<void> _reloadLibrary() async {
    final presets = await _presetStore.loadProcessorPresets(_presetTarget!);
    if (mounted) {
      setState(() {
        _library = presets;
        _libraryLoaded = true;
      });
    }
  }

  void _editPresetName({ProcessorPreset? preset}) {
    _renamingPreset = preset != null;
    _preset = preset;
    _presetName.text = preset?.name ?? '';
    _go(_ChannelPage.presetName);
  }

  Future<void> _savePreset() async {
    final invalid = validateProcessorPresetName(_presetName.text);
    if (invalid != null) {
      _message(invalid, error: true);
      return;
    }
    await _run(() async {
      final target = _presetTarget!;
      final error = _renamingPreset
          ? await _presetStore.renameProcessorPreset(
              target, _preset!.id, _presetName.text)
          : await _presetStore.saveProcessorPreset(target, _presetName.text);
      if (!mounted) return;
      if (error != null) {
        _message(error, error: true);
      } else {
        dropFieldFocus(context);
        setState(() {
          _popPage();
          if (_page == _ChannelPage.preset) _history.removeLast();
        });
        await _reloadLibrary();
      }
    });
  }

  Future<void> _reviewProcessor([ProcessorPreset? preset]) async {
    if (_pending) return;
    final target = _presetTarget!;
    ProcessorPresetReview? proposal;
    await _run(() async {
      proposal = preset == null
          ? await _presetStore.prepareInputPaste(target)
          : await _presetStore.prepareProcessorPreset(target, preset);
    });
    final review = proposal;
    if (!mounted || review == null || _presetTarget != target) return;
    if (review.changes == 0) {
      _message(review.status);
      return;
    }
    if (!await _confirm(
            preset == null
                ? 'Paste ${target.kind.label}?'
                : 'Recall “${preset.name}”?',
            review.message,
            preset == null ? 'Paste' : 'Recall') ||
        !mounted) {
      return;
    }
    await _run(() async {
      final result = await _presetStore.applyProcessorPreset(review);
      _message(result.error ?? review.status, error: !result.ok);
    });
  }

  Future<void> _deletePreset() async {
    final preset = _preset!;
    final name = preset.name;
    if (!await _confirm(
            'Delete preset?', 'Delete “$name” from this device?', 'Delete') ||
        !mounted) {
      return;
    }
    await _run(() async {
      final error =
          await _presetStore.deleteProcessorPreset(_presetTarget!, preset.id);
      if (!mounted) return;
      if (error != null) {
        _message(error, error: true);
      } else {
        setState(_popPage);
        await _reloadLibrary();
      }
    });
  }

  void _copyProcessor() {
    _report(_presetStore.copyInputProcessor(_presetTarget!), 'Processor copied.');
  }

  /// The place of every icon, color and picture at the start of a row.
  Widget _mark(Widget mark) => SizedBox.square(
      dimension: AppDesign.iconSize,
      child: IconTheme.merge(
          data: const IconThemeData(size: AppDesign.iconSize), child: mark));

  Widget _option(String label, IconData icon, VoidCallback? action,
      {String? reason, Widget? leading, bool navigates = true,
      String value = '', Widget? end, bool section = true}) {
    final run = _pending || reason != null ? null : action;
    if (section) {
      return ConsoleLinkRow(
          label: label,
          value: value,
          icon: icon,
          leading: leading,
          arrow: navigates ? Icons.chevron_right : null,
          unavailableReason: reason,
          end: end,
          onPressed: run == null ? null : (_) => run());
    }
    return ConsoleKey(
        height: AppDesign.controlHeight,
        width: double.infinity,
        label: label,
        unavailableReason: reason,
        onPressed: run,
        glyph: Row(spacing: AppDesign.spaceMd, children: [
          _mark(leading ?? Icon(icon)),
          Expanded(
              child: ConsoleShrink(child: Text(label, maxLines: 1, overflow: TextOverflow.ellipsis))),
          if (reason == null && navigates)
            const ConsoleEndIcon(Icons.chevron_right),
        ]));
  }

  Widget _overview() {
    final p = ConsolePalette.of(context);
    final target = widget.target;
    final limit = widget.store.nameByteLimit;
    final bytes = limit == null ? 0 : utf8.encode(_text.text).length;
    final left = limit == null ? null : limit - bytes;
    final canName = widget.store.canChange(target, 'name');
    final nameUnavailable = _pending || !canName ? null : _nameUnavailable;
    final colorChoices = widget.store.colorsForChannel(target);
    final colorError = widget.store.colorEditError(target);
    final iconError = widget.store.iconEditError(target);
    final artwork = widget.store.resolveChannelIcon(target);
    final color = colorChoices
        .where((c) => c.value == widget.store.colorForChannel(target))
        .firstOrNull;
    final assignments = widget.store.assignmentsForChannel(target);
    final name = [
      if (canName || _text.text.isNotEmpty) ConsoleSectionRow(children: [
        Expanded(
            child: Padding(
                padding:
                    const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
                child: Row(spacing: AppDesign.spaceMd, children: [
                  _mark(Icon(canName
                      ? Icons.edit_outlined
                      : Icons.label_outline)),
                  Expanded(
                      child: Semantics(
                          label: 'Channel name',
                          child: TextField(
                              controller: _text,
                              autocorrect: false,
                              enableSuggestions: false,
                              enabled: canName && !_pending && nameUnavailable == null,
                              style: AppDesign.type(AppDesign.controlLabel,
                                  color: p.text, weight: FontWeight.w600),
                              decoration: InputDecoration(
                                  hintText: widget.store.nameCanBeEmpty(target)
                                      ? 'Default name'
                                      : 'Channel name',
                                  isDense: true,
                                  contentPadding: const EdgeInsets.symmetric(
                                      vertical: AppDesign.spaceMd),
                                  filled: false,
                                  border: InputBorder.none,
                                  enabledBorder: InputBorder.none,
                                  focusedBorder: InputBorder.none,
                                  disabledBorder: InputBorder.none),
                              onChanged: (_) => _nameChanged(),
                              onSubmitted: (_) {
                                if (_canRename) _rename();
                              }))),
                  // Only where it matters.
                  if (canName && left != null && left <= 3)
                    Text(left < 0 ? '${-left} too long' : '$left left',
                        style: AppDesign.type(AppDesign.smallLabel,
                            color: left < 0
                                ? p.readable(p.mute)
                                : p.mutedText)),
                ]))),
        if (canName && _nameTouched) ...[
          ConsoleIconKey(
              label: 'Undo',
              icon: Icons.undo,
              onPressed: _pending
                  ? null
                  : () {
                      _text.text = _shownName;
                      _nameChanged();
                    }),
          ConsoleIconKey(
              label: 'Rename channel',
              icon: Icons.check,
              foreground: _canRename ? p.accent : null,
              onPressed: _canRename ? _rename : null),
        ],
      ]),
    ];
    final rows = [
      if (colorChoices.isNotEmpty && widget.store.canChange(target, 'color'))
        _option('Color', Icons.palette_outlined,
            () => _appearance(false),
            reason: colorError,
            value: color?.label ?? '',
            leading: color == null || color.rgb == null && !color.inverted
                ? null
                : ChannelColorChip(color)),
      if (widget.store.canChange(target, 'icon'))
        _option('Icon', Icons.image_outlined, () => _appearance(true),
          reason: iconError,
          leading: artwork.selection.kind == ChannelIconKind.none
              ? null
              : ChannelIconArtwork(artwork,
                  color: iconError == null ? p.text : p.disabledText)),
      if (assignments.isNotEmpty)
        _option('Quick Assign', Icons.playlist_add_check,
            () => _go(_ChannelPage.assign)),
      if (widget.muteLock case final lock?
          when widget.store.canChange(target, 'mute'))
        _option(lock.locked() ? 'Unlock mute' : 'Lock mute',
            lock.locked() ? Icons.lock : Icons.lock_open,
            () => _run(lock.toggle),
            navigates: false),
      if (widget.onChoose case final choose?)
        _option('Several channels', Icons.checklist, () {
          Navigator.pop(context);
          choose();
        }, navigates: false),
      if (_moreRows().isNotEmpty)
        _option('More', Icons.more_horiz, () => _go(_ChannelPage.more)),
    ];
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      if (name.isNotEmpty) ConsoleSections(children: name),
      if (name.isNotEmpty && rows.isNotEmpty)
        const SizedBox(height: AppDesign.spaceMd),
      if (rows.isNotEmpty) ConsoleSections(children: rows),
      // Below the rows, so that none of them moves.
      if (_nameError ?? nameUnavailable case final error?)
        Padding(
            padding: AppDesign.panelPadding,
            child: ConsoleText(error, tone: ConsoleTextTone.warning)),
    ]);
  }

  List<ChannelColorChoice> get _appearanceChoices =>
      widget.store.colorsForChannel(widget.target);

  String? get _appearanceError {
    if (_colorContext !=
        widget.store.channelEditContext(widget.target, 'color')) {
      return 'Strip changed. Reopen Color.';
    }
    return widget.store.colorEditError(widget.target);
  }

  Widget _appearancePage() {
    final p = ConsolePalette.of(context);
    final choices = _appearanceChoices;
    final error = _appearanceError;
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      LayoutBuilder(builder: (context, box) {
        const gap = AppDesign.spaceSm;
        final columns = ((box.maxWidth + gap) / (AppDesign.controlHeight + gap))
            .floor()
            .clamp(1, 99);
        final size = (box.maxWidth + gap) / columns - gap;
        return Wrap(spacing: gap, runSpacing: gap, children: [
            for (final c in choices)
              _swatch(
                  size: size,
                  label: c.label,
                  selected: _appearanceValue == c.value,
                  onTap: _pending || error != null
                      ? null
                      : () {
                          setState(() => _appearanceValue = c.value);
                          _applyAppearance();
                        },
                  color: _colorFill(c, p),
                  child: _colorGlyph(c, p, size)),
          ]);
      }),
      const SizedBox(height: AppDesign.spaceMd),
      Text(
          error ??
              [
                choices
                        .where((c) => c.value == _appearanceValue)
                        .firstOrNull
                        ?.label ??
                    'Choose a color',
                if (_colorContext?.paired == true) 'both channels',
              ].join(', '),
          style: AppDesign.type(AppDesign.body, color: p.mutedText)),
    ]);
  }

  Widget _iconSearchField() => TextField(
        controller: _iconSearch,
        autocorrect: false,
        enableSuggestions: false,
        textInputAction: TextInputAction.search,
        onChanged: (_) => setState(() => _allIcons = false),
        decoration: InputDecoration(
          hintText: 'Search icons',
          prefixIcon: const ConsoleSearchIcon(),
          suffixIcon: _iconSearch.text.isEmpty
              ? null
              : ConsoleIconButton(
                  label: 'Clear search',
                  onPressed: () => setState(_iconSearch.clear),
                  child: const Icon(Icons.clear),
                ),
        ),
      );

  /// Selectable color or icon tile with its own selected outline.
  Widget _swatch({
    required double size,
    required String label,
    required bool selected,
    required VoidCallback? onTap,
    required Color color,
    Widget? child,
  }) {
    final p = ConsolePalette.of(context);
    return Semantics(
        label: label,
        button: true,
        selected: selected,
        child: Tooltip(
            message: label,
            excludeFromSemantics: true,
            child: InkWell(
                onTap: onTap,
                borderRadius: BorderRadius.circular(AppDesign.fieldRadius),
                child: Container(
                    width: size,
                    height: size,
                    padding: const EdgeInsets.all(AppDesign.spaceXs),
                    decoration: BoxDecoration(
                        color: color,
                        borderRadius:
                            BorderRadius.circular(AppDesign.fieldRadius),
                        border: Border.all(
                            color: selected ? p.selectedLine : p.line,
                            width: selected ? 3 : 1)),
                    child: child))));
  }

  Widget _iconPage() {
    final p = ConsolePalette.of(context);
    final target = widget.target;
    final error = widget.store.iconEditError(target);
    final current = _iconSelection;
    final resolved = widget.store.resolveChannelIcon(target);
    final query = _iconSearch.text.trim().toLowerCase();
    final matches = openFaderIcons.where((icon) => query.isEmpty
        ? _allIcons || icon.common
        : icon.matches(query)).toList();
    final imported = widget.store.importedChannelIcons.indexed
        .where((item) => 'imported image ${item.$1 + 1}'.contains(query))
        .toList();
    final missing = current.kind == ChannelIconKind.imported && resolved.imagePath == null ||
        current.kind == ChannelIconKind.catalog && openFaderIcon(current.id) == null;
    final enabled = !_pending && error == null;
    Widget tile(ChannelIconSelection selection, String label, double size) {
      final selected = current == selection;
      return Semantics(
        label: label,
        button: true,
        selected: selected,
        enabled: enabled,
        hint: error,
        child: Tooltip(
          message: label,
          excludeFromSemantics: true,
          child: Material(
            color: selected ? p.selected : p.well,
            shape: RoundedRectangleBorder(
              borderRadius: AppDesign.actionCorners,
              side: BorderSide(color: selected ? p.accent : p.line, width: selected ? 2 : 1),
            ),
            child: InkWell(
              borderRadius: AppDesign.actionCorners,
              onTap: !enabled ? null : () => _run(() => _saveIcon(selection)),
              child: SizedBox.square(
                dimension: size,
                child: Stack(alignment: Alignment.center, children: [
                  Padding(padding: const EdgeInsets.all(AppDesign.spaceSm),
                      child: ChannelIconArtwork(widget.store.resolveChannelIcon(target, selection))),
                  if (selected)
                    Positioned(right: 0, top: 0, child: Icon(Icons.check_circle,
                        size: AppDesign.removeIconSize, color: p.accent)),
                ]),
              ),
            ),
          ),
        ),
      );
    }
    return LayoutBuilder(builder: (context, box) {
        const gap = AppDesign.spaceXs;
        final min = ConsoleDensity.of(context).largeTargets
            ? AppDesign.controlHeight : AppDesign.touchTarget;
        final columns = ((box.maxWidth + gap) / (min + gap)).floor().clamp(1, openFaderIcons.length);
        final size = (box.maxWidth + gap) / columns - gap;
        return ConsoleReasonTap(reason: error, child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          if (missing)
            Text(resolved.reason ?? 'Icon unavailable',
                style: AppDesign.type(AppDesign.body, color: p.readable(p.mute))),
          if (matches.isEmpty && imported.isEmpty)
            const Center(child: Text('No matching icons')),
          Wrap(spacing: gap, runSpacing: gap, children: [
            for (final icon in matches)
              tile(ChannelIconSelection.catalog(icon.id), icon.label, size),
          ]),
          if (imported.isNotEmpty) ...[
            const SizedBox(height: AppDesign.spaceSm),
            Wrap(spacing: gap, runSpacing: gap, children: [
              for (final (index, image) in imported)
                Row(mainAxisSize: MainAxisSize.min, children: [
                  tile(image, 'Imported image ${index + 1}', size),
                  ConsoleIconButton(
                    label: 'Remove imported image ${index + 1}',
                    onPressed: !enabled ? null : () => _removeImportedIcon(image),
                    child: const Icon(Icons.delete_outline, size: AppDesign.removeIconSize),
                  ),
                ]),
            ]),
          ],
        ]));
      });
  }

  Widget _iconActions() {
    final enabled = !_pending && widget.store.iconEditError(widget.target) == null;
    final current = _iconSelection;
    Widget choice(String label, ChannelIconSelection value, String hint) =>
        Expanded(child: Tooltip(message: hint, child: ConsoleButton(
          label: label,
          selected: current == value,
          onPressed: !enabled ? null : () => _run(() => _saveIcon(value)),
        )));
    return Row(children: [
      choice('Auto', const ChannelIconSelection.followProvider(), 'Follow the mixer icon'),
      const SizedBox(width: AppDesign.spaceXs),
      choice('None', const ChannelIconSelection.none(), 'Hide the channel icon'),
      const SizedBox(width: AppDesign.spaceXs),
      Expanded(child: ConsoleButton(label: 'Import',
        icon: Icons.add_photo_alternate_outlined, onPressed: enabled ? _importIcon : null)),
    ]);
  }

  Widget _assignPage() => LayoutBuilder(builder: (context, box) {
        final choices = widget.store.assignmentsForChannel(widget.target);
        final p = ConsolePalette.of(context);
        const gap = AppDesign.spaceSm;
        const minTile = AppDesign.touchTarget + AppDesign.spaceXl;
        final columns =
            ((box.maxWidth + gap) / (minTile + gap)).floor().clamp(1, 4);
        final extent = (box.maxWidth - gap * (columns - 1)) / columns;
        return Wrap(spacing: gap, runSpacing: gap, children: [
          for (final choice in choices)
            Builder(builder: (context) {
              final current =
                  widget.store.assignmentForChannel(widget.target, choice.id);
              final guard =
                  widget.store.channelEditContext(widget.target, choice.id);
              final unavailable = widget.store
                      .assignmentEditError(widget.target, choice.id) ??
                  (current == null ? 'Assignment state is unavailable.' : null);
              final selected = current == true;
              final sending = _pending && _assignmentPendingId == choice.id;
              final failed = _assignmentErrorId == choice.id;
              final reason =
                  unavailable ?? (failed ? _assignmentFailure : null);
              final enabled =
                  !_pending && unavailable == null && current != null;
              void toggle() {
                if (guard ==
                    widget.store.channelEditContext(widget.target, choice.id)) {
                  _assign(choice.id, !current!, current);
                } else {
                  _message('Assignment changed. Review it.', error: true);
                }
              }
              void explain() => _info(choice.label, reason!);
              final status = sending
                  ? SizedBox.square(
                      dimension: AppDesign.removeIconSize,
                      child: CircularProgressIndicator(
                          strokeWidth: 2, color: p.selectedLine))
                  : Icon(
                      failed
                          ? Icons.error_outline
                          : selected
                              ? Icons.check_circle
                              : Icons.circle_outlined,
                      size: AppDesign.removeIconSize,
                      color: failed
                          ? p.readable(p.mute)
                          : selected
                              ? p.selectedLine
                              : p.mutedText);
              final indicator = guard?.paired == true
                  ? Row(mainAxisSize: MainAxisSize.min, children: [
                      status,
                      const SizedBox(width: AppDesign.spaceXs),
                      Icon(Icons.link,
                          size: AppDesign.removeIconSize, color: p.mutedText),
                    ])
                  : status;
              return SizedBox.square(
                  dimension: extent,
                  child: Semantics(
                      label: guard?.paired == true
                          ? '${choice.label}, linked pair'
                          : choice.label,
                      button: true,
                      enabled: enabled,
                      selected: current,
                      toggled: current,
                      value: sending
                          ? 'Sending change'
                          : current == null
                              ? 'State unavailable'
                              : null,
                      onTap: enabled ? toggle : null,
                      customSemanticsActions: !_pending && reason != null
                          ? {
                              const CustomSemanticsAction(
                                  label: 'Why unavailable'): explain,
                            }
                          : null,
                      child: ExcludeSemantics(
                          child: Container(
                              decoration: BoxDecoration(
                                  color: selected
                                      ? p.selectionFill
                                      : unavailable != null
                                          ? p.well
                                          : p.navigationTile,
                                  borderRadius: AppDesign.radius,
                                  border: Border.all(
                                      width: 2,
                                      color: failed
                                          ? p.readable(p.mute)
                                          : selected
                                              ? p.selectedLine
                                              : p.line)),
                              child: Material(
                                  color: Colors.transparent,
                                  child: InkWell(
                                      borderRadius: AppDesign.radius,
                                      onTap: enabled
                                          ? toggle
                                          : !_pending && reason != null
                                              ? explain
                                              : null,
                                      onLongPress: !_pending && reason != null
                                          ? explain
                                          : null,
                                      child: Padding(
                                          padding: const EdgeInsets.all(
                                              AppDesign.spaceXs),
                                          child: Column(
                                              mainAxisAlignment:
                                                  MainAxisAlignment.center,
                                              children: [
                                                Text(choice.label,
                                                    maxLines: 3,
                                                    overflow:
                                                        TextOverflow.ellipsis,
                                                    textAlign: TextAlign.center,
                                                    style: AppDesign.type(
                                                        AppDesign.smallLabel,
                                                        color:
                                                            enabled || sending
                                                                ? p.text
                                                                : p.mutedText,
                                                        weight:
                                                            FontWeight.w600)),
                                                const SizedBox(
                                                    height: AppDesign.spaceXs),
                                                indicator,
                                              ]))))))));
            }),
          if (choices.isEmpty)
            const Text('Assignments are no longer available.'),
        ]);
      });

  Widget _morePage() => ConsoleSections(children: _moreRows());

  List<Widget> _moreRows() {
    final target = widget.target;
    final partner = widget.store.linkPartnerForChannel(target);
    final peer = partner == null ? null : widget.store.captureNameTarget(partner);
    final linked = widget.store.linkedForChannel(target);
    final action = linked == true ? 'Unlink' : 'Link';
    final label = peer == null || linked == null
        ? 'Stereo link'
        : '$action ${_pairLabel(target.channel < peer.channel ? [target, peer] : [peer, target])}';
    final linkError = widget.store.linkEditError(target);
    final processing = widget.processing;
    final selection = _iconSelection;
    final library = widget.store;
    return [
      if (_followed)
        ConsolePreferenceRow(
            label: 'Follow source name',
            trailing: ConsoleToggle(
              label: 'Follow source name',
              value: widget.store.followsSourceName(target) == true,
              onChanged: _pending || !widget.store.canFollowSourceName(target)
                  ? null
                  : (on) => widget.store.followSourceName(target, on))),
      if (widget.onAllNames case final all?)
        _option('All channel names', Icons.label_outline, () {
          // A name that is typed here is kept.
          if (_canRename) return unawaited(_rename(then: all));
          Navigator.pop(context);
          all();
        }, navigates: false),
      // Those of one processor are on the page of the channel.
      if (library is ChannelPresetStore && processing != null)
        _option('Channel presets', Icons.bookmarks_outlined, () {
          _panel = GlobalKey<ChannelPresetPanelState>();
          _go(_ChannelPage.channelPresets);
        },
            reason: (library as ChannelPresetStore)
                .channelProcessingError(processing))
      else if (widget.presets.isNotEmpty)
        _option('Presets', Icons.library_music_outlined,
            () => _go(_ChannelPage.presets)),
      if (selection.kind != ChannelIconKind.followProvider &&
          widget.store.canChange(target, 'icon') &&
          widget.store.nativeIconEditError(target, selection) == null)
        _option('Send icon to mixer', Icons.upload_outlined,
            () => _sendIcon(selection),
            navigates: false),
      if (widget.store.canChange(target, 'link'))
        _option(label, Icons.link, () => _link(linked != true),
            reason: linkError,
            leading: Icon(linked == true ? Icons.link : Icons.link_off)),
      if (processing != null) ...[
        _option('Copy processing', Icons.copy_outlined, _copyProcessing,
            reason: _clipboardStore.channelProcessingError(processing),
            navigates: false,
            end: ConsoleIconButton(
                label: 'About processing clipboard',
                onPressed: _pending ? null : _clipboardInfo,
                child: const Icon(Icons.info_outline))),
        if (_clipboardStore.channelProcessingCopied(processing))
          _option('Paste processing', Icons.content_paste, _pasteProcessing,
            reason: _clipboardStore.channelProcessingError(processing,
                paste: true)),
      ],
    ];
  }

  Widget _libraryPage() {
    final target = _presetTarget!;
    final error = _presetStore.presetTargetError(target);
    final pasteError = error ?? _presetStore.processorPasteError(target);
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      ConsoleKeys(columns: 2, children: [
      _option('Save', Icons.add, () => _editPresetName(),
          reason: error, navigates: false, section: false),
      _option('Reload', Icons.refresh, () => _run(_reloadLibrary),
          reason: error, navigates: false, section: false),
      _option('Copy', Icons.copy_outlined, _copyProcessor,
          reason: error, navigates: false, section: false),
      if (_presetStore.inputProcessorCopied(target))
        _option('Paste', Icons.content_paste, _reviewProcessor,
            reason: pasteError, navigates: false, section: false),
      ]),
      const SizedBox(height: AppDesign.spaceMd),
      if (_library.isNotEmpty) const ConsolePopoverTitle('Saved'),
      if (_library.isNotEmpty)
        ConsoleSections(children: [
          for (final preset in _library)
            _option(preset.name, Icons.tune, () {
              _preset = preset;
              _go(_ChannelPage.preset);
            }),
        ])
      else if (_libraryLoaded)
        const Padding(
            padding: AppDesign.panelPadding,
            child: Text('No user presets saved.')),
    ]);
  }

  Widget _presetPage(String? error) =>
      Column(spacing: AppDesign.spaceSm, children: [
        _option('Recall', Icons.settings_backup_restore,
            () => _reviewProcessor(_preset!),
            reason: error, section: false),
        ConsoleKeys(columns: 2, children: [
          _option('Rename', Icons.edit_outlined,
              () => _editPresetName(preset: _preset),
              reason: error, navigates: false, section: false),
          _option('Delete', Icons.delete_outline, _deletePreset,
              reason: error, navigates: false, section: false),
        ]),
      ]);

  Widget _body() => switch (_page) {
        _ChannelPage.overview => _overview(),
        _ChannelPage.color => _appearancePage(),
        _ChannelPage.icon => _iconPage(),
        _ChannelPage.assign => _assignPage(),
        _ChannelPage.more => _morePage(),
        _ChannelPage.presets => ConsoleSections(children: [
            for (final target in widget.presets)
              _option(
                  target.kind.label, Icons.tune, () => _openLibrary(target)),
          ]),
        _ChannelPage.channelPresets => ChannelPresetPanel(
            key: _panel,
            store: widget.store as ChannelPresetStore,
            target: widget.processing!,
            onApplying: (value) {
              if (mounted) setState(() => _clipboardActive = value);
            }),
        _ChannelPage.library => _libraryPage(),
        _ChannelPage.preset => _presetPage(
            _presetStore.presetTargetError(_presetTarget!)),
        _ChannelPage.presetName => TextField(
            controller: _presetName,
            autocorrect: false,
            enableSuggestions: false,
            enabled: !_pending &&
                _presetStore.presetTargetError(_presetTarget!) == null,
            decoration: InputDecoration(
                labelText: 'Preset name',
                helperText: ' ',
                errorText: _presetStore.presetTargetError(_presetTarget!),
                errorMaxLines: 4),
            onSubmitted: (_) {
              if (!_pending) _savePreset();
            }),
        _ChannelPage.info => Text(_infoText),
        _ChannelPage.confirm => switch ((_linkReview, _processingReview)) {
            (final ChannelLinkReview pair, _) => _linkChanges(pair),
            (_, final ChannelProcessingPaste paste) => ChannelPasteReview(paste),
            _ => Text(_confirmText),
          },
      };

  Widget _linkChanges(ChannelLinkReview review) {
    final p = ConsolePalette.of(context);
    if (!widget.store.linkReviewCurrent(review)) {
      return Text('Pair changed. Review again.',
          style: AppDesign.type(AppDesign.body, color: p.amber));
    }
    final from = AppDesign.type(AppDesign.body, color: p.mutedText);
    final to = AppDesign.type(AppDesign.body,
        color: p.accent, weight: FontWeight.w600);
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      for (final member in review.members)
        Container(
            margin: const EdgeInsets.only(bottom: AppDesign.spaceSm),
            padding: AppDesign.controlPadding,
            decoration: BoxDecoration(color: p.well, borderRadius: AppDesign.radius),
            child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
              Text([
                _identityLabel(member),
                if (member.name?.trim().isNotEmpty == true) member.name!,
              ].join(' · '), style: AppDesign.type(AppDesign.controlLabel,
                  color: p.text, weight: FontWeight.w600)),
              for (final row in review.changes.where((c) => c.key == member.key))
                Padding(
                    padding: const EdgeInsets.only(top: AppDesign.spaceXs),
                    child: Wrap(
                        spacing: AppDesign.spaceSm,
                        alignment: WrapAlignment.spaceBetween,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          Text(row.label, style: from),
                          Text.rich(TextSpan(style: from, children: [
                            TextSpan(text: '${row.before} → '),
                            TextSpan(text: row.after, style: to),
                          ])),
                        ])),
            ])),
    ]);
  }

  String get _title => switch (_page) {
        _ChannelPage.overview => _identityLabel(widget.target),
        _ChannelPage.color => 'Color',
        _ChannelPage.icon => widget.target.name?.trim().isNotEmpty == true
            ? widget.target.name! : _identityLabel(widget.target),
        _ChannelPage.assign => 'Quick Assign',
        _ChannelPage.more => 'More',
        _ChannelPage.presets => 'Presets',
        _ChannelPage.channelPresets => 'Channel presets',
        _ChannelPage.library => '${_presetTarget!.kind.label} presets',
        _ChannelPage.preset => _preset!.name,
        _ChannelPage.presetName =>
          _renamingPreset ? 'Rename preset' : 'Save preset',
        _ChannelPage.info => _infoTitle,
        _ChannelPage.confirm => _confirmTitle,
      };

  Widget? _footer() {
    switch (_page) {
      case _ChannelPage.icon:
        return _iconActions();
      case _ChannelPage.presetName:
        return ConsoleButton(
            label: _renamingPreset ? 'Rename' : 'Save',
            variant: ConsoleButtonVariant.primary,
            size: ConsoleButtonSize.regular,
            onPressed: _pending ||
                    _presetStore.presetTargetError(_presetTarget!) != null
                ? null
                : _savePreset);
      case _ChannelPage.confirm:
        return Row(children: [
          Expanded(
              child: ConsoleButton(
                  label: 'Cancel',
                  size: ConsoleButtonSize.regular,
                  onPressed:
                      _pending ? null : () => _resolveConfirmation(false))),
          const SizedBox(width: AppDesign.spaceSm),
          Expanded(
              child: ConsoleButton(
                  label: _confirmAction,
                  variant: ConsoleButtonVariant.primary,
                  size: ConsoleButtonSize.regular,
                  onPressed: _pending ||
                          _linkReview != null &&
                              !widget.store.linkReviewCurrent(_linkReview!)
                      ? null
                      : () => _resolveConfirmation(true))),
        ]);
      default:
        return null;
    }
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
      animation: widget.store,
      builder: (context, _) {
        final p = ConsolePalette.of(context);
        final pageKey = ValueKey(_pageVersion);
        final overview = _page == _ChannelPage.overview;
        final rows = _rows;
        Widget inset(Widget child) => Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: child);
        final height = widget.icons || widget.colors
            ? AppDesign.controlHeight * 7 + AppDesign.space2xl
            : rows == null
                ? null
                : AppDesign.panelPadding.vertical +
                    AppDesign.controlHeight +
                    AppDesign.spaceSm +
                    // A page with keys of its own needs some room for them.
                    (overview ? rows : math.max(rows, AppDesign.touchTarget * 5));
        return PopScope(
            canPop: !_pending && !_clipboardActive,
            child: SizedBox(
                height: height,
                child: Padding(
                    padding: const EdgeInsets.symmetric(
                        vertical: AppDesign.spaceMd),
                    child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          inset(SizedBox(
                              height: AppDesign.controlHeight,
                              child: Row(children: [
                                if (_history.length > 1) ...[
                                  SizedBox.square(
                                      dimension: AppDesign.touchTarget,
                                      child: ConsoleIconButton(
                                          label: 'Back',
                                          onPressed: _pending ? null : _back,
                                          child:
                                              const Icon(Icons.arrow_back))),
                                  const SizedBox(width: AppDesign.spaceSm),
                                ] else if (overview)
                                  // Over the icons of the rows.
                                  const SizedBox(width: AppDesign.spaceMd),
                                Expanded(
                                    child: ConsoleShrink(child: Text(_title,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: AppDesign.type(
                                            AppDesign.sectionTitle,
                                            color: p.text,
                                            weight: FontWeight.w600)))),
                                if (_page == _ChannelPage.icon &&
                                    _iconSearch.text.trim().isEmpty) ...[
                                  const SizedBox(width: AppDesign.spaceSm),
                                  ConsoleButton(
                                    label: _allIcons ? 'Common' : 'All icons',
                                    onPressed: _pending ? null : () {
                                      dropFieldFocus(context);
                                      setState(() => _allIcons = !_allIcons);
                                    },
                                  ),
                                ],
                                if (widget.onOpen case final open?
                                    when _page == _ChannelPage.overview) ...[
                                  const SizedBox(width: AppDesign.spaceSm),
                                  SizedBox.square(
                                      dimension: AppDesign.touchTarget,
                                      child: ConsoleIconButton(
                                          label: 'Open EQ and dynamics',
                                          onPressed: _pending || _clipboardActive
                                              ? null
                                              : () {
                                                  Navigator.pop(context);
                                                  open();
                                                },
                                          child: const Icon(Icons.tune))),
                                ],
                                const SizedBox(width: AppDesign.spaceSm),
                                SizedBox.square(
                                    dimension: AppDesign.touchTarget,
                                    child: ConsoleIconButton(
                                        label: 'Close channel settings',
                                        onPressed: _pending || _clipboardActive
                                            ? null
                                            : () => Navigator.pop(context),
                                        child: const Icon(Icons.close))),
                              ]))),
                          const SizedBox(height: AppDesign.spaceSm),
                          if (_page == _ChannelPage.icon) inset(_iconSearchField()),
                          Flexible(
                              fit: height == null ? FlexFit.loose : FlexFit.tight,
                              child: ClipRect(
                                  child: _ChannelPageContents(
                                key: pageKey,
                                scrollKey: _allIcons ? null : _iconSearch.text,
                                body: _body(),
                                footer: _footer(),
                                onRows: overview
                                    ? (rows) => _rows ??= rows
                                    : null,
                                // Rows stay whole while a change is on its way.
                                status: _pending && !overview
                                    ? (_readingPair
                                        ? 'Checking pair…'
                                        : _page == _ChannelPage.assign
                                        ? 'Sending assignment…'
                                        : 'Applying change…')
                                    : _status,
                                statusError: _statusError && !_pending,
                                onCancel: _clipboardActive && _pending
                                    ? _clipboardStore.cancelChannelProcessing
                                    : null))),
                        ]))));
      });
}

/// Each page has a scroll position of its own.
class _ChannelPageContents extends StatefulWidget {
  final Widget body;
  final String? scrollKey;
  final Widget? footer;
  final String? status;
  final bool statusError;
  final VoidCallback? onCancel;

  /// Told how high the body is, where the panel is made to fit it.
  final ValueChanged<double>? onRows;
  const _ChannelPageContents({
    super.key,
    required this.body,
    required this.scrollKey,
    this.footer,
    this.status,
    required this.statusError,
    this.onCancel,
    this.onRows,
  });
  @override
  State<_ChannelPageContents> createState() => _ChannelPageContentsState();
}

class _ChannelPageContentsState extends State<_ChannelPageContents> {
  final _scroll = ScrollController();

  @override
  void didUpdateWidget(_ChannelPageContents oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.scrollKey != widget.scrollKey && _scroll.hasClients) {
      _scroll.jumpTo(0);
    }
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final status = widget.status;
    final below = status != null || widget.onCancel != null || widget.footer != null;
    return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
      Flexible(
          fit: widget.onRows == null ? FlexFit.tight : FlexFit.loose,
          child: Scrollbar(
              thumbVisibility: true,
              controller: _scroll,
              child: NotificationListener<ScrollMetricsNotification>(
                  onNotification: (note) {
                    if (note.depth == 0) {
                      widget.onRows?.call(note.metrics.extentTotal);
                    }
                    return false;
                  },
                  child: SingleChildScrollView(
                      controller: _scroll,
                      // The bar of the list lies in the margin.
                      padding: EdgeInsets.fromLTRB(
                          AppDesign.spaceMd,
                          AppDesign.spaceSm,
                          AppDesign.spaceMd,
                          below ? AppDesign.spaceXs : 0),
                      child: widget.body)))),
      if (status != null) ...[
        const SizedBox(height: AppDesign.spaceXs),
        ConsoleStatusLine(status,
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            tone: widget.statusError
                ? ConsoleTextTone.warning
                : ConsoleTextTone.muted),
      ],
      if (widget.onCancel != null)
        Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: ConsoleButton(
                label: 'Cancel operation', onPressed: widget.onCancel))
      else if (widget.footer != null) ...[
        const SizedBox(height: AppDesign.spaceXs),
        Container(
            constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: widget.footer),
      ],
    ]);
  }
}
