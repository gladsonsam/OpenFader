import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../page_layout.dart';
import 'layer_step_editor.dart';

/// The mixes a fader for [strip] can always stay in, by key. None where the
/// mixer has no such control.
Map<String, String> pieceMixes(MixerController controller, String strip) => {
  for (final MapEntry(key: mix, value: found)
      in controller.layoutCatalog([strip])?.mixes.entries ??
          const <MapEntry<String, LayoutMix>>[])
    if (controller.offersTarget(strip, mix)) mix: found.name,
};

/// A button that opens a mix and sets levels and mutes. [tile] is the one to
/// change. Null when it stays as it is.
Future<PagePiece?> editPieceButton(
  BuildContext context,
  MixerController controller,
  PagePiece? tile,
) {
  final catalog = controller.layoutCatalog();
  if (catalog == null || catalog.mixes.isEmpty) return Future.value();
  return showConsoleDialog<PagePiece>(
    context,
    builder: (_) => _PieceButtonDialog(controller, catalog, tile),
  );
}

class _PieceButtonDialog extends StatefulWidget {
  final MixerController controller;
  final PieceCatalog catalog;
  final PagePiece? tile;
  const _PieceButtonDialog(this.controller, this.catalog, this.tile);

  @override
  State<_PieceButtonDialog> createState() => _PieceButtonDialogState();
}

class _PieceButtonDialogState extends State<_PieceButtonDialog> {
  late final _name = TextEditingController(text: widget.tile?.caption);
  late String _mix =
      widget.tile?.mix ??
      widget.catalog.activeMix ??
      widget.catalog.mixes.keys.first;
  late String _strip = widget.tile?.strip ?? '';
  late List<LayerTarget> _steps = widget.tile?.actions ?? const [];
  LayerActionMenu? _menu;

  static const _nameWidth = AppDesign.touchTarget * 3;

  @override
  void initState() {
    super.initState();
    _inspect();
  }

  Future<void> _inspect() async {
    final menu = await widget.catalog.inspectActions?.call();
    if (mounted) {
      setState(() => _menu = menu ?? const LayerActionMenu.disabled());
    }
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  PagePiece get _next {
    final tile = widget.tile;
    final (width, height) = PieceKind.shortcut.normal;
    return PagePiece(
      control: PieceKind.shortcut,
      mix: _mix,
      strip: _strip.isEmpty ? null : _strip,
      caption: _name.text.trim(),
      actions: _steps,
      screen: tile?.screen ?? 0,
      x: tile?.x ?? 0,
      y: tile?.y ?? 0,
      width: tile?.width ?? width,
      height: tile?.height ?? height,
    );
  }

  Widget _choice({
    required String label,
    required String value,
    required List<(String, String)> options,
    required ValueChanged<String> onChanged,
  }) => Row(
    children: [
      SizedBox(
        width: _nameWidth,
        child: ConsoleText(
          label,
          tone: ConsoleTextTone.muted,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
      ),
      Expanded(
        child: ConsoleSelect<String>(
          label: label,
          expand: true,
          maxWidth: double.infinity,
          value: value,
          options: options,
          onChanged: onChanged,
        ),
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final names = {
      for (final option in widget.controller.layerChannels)
        option.key: option.name,
    };
    final mixes = widget.catalog.mixes;
    final next = _next;
    final able =
        next.valid &&
        widget.catalog.supports(next) &&
        (_steps.isEmpty || _menu?.accepts(_steps) == true);
    return ConsoleDialog(
      title: 'Button',
      content: SizedBox(
        width: AppDesign.dialogMaxWidth,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceMd,
          children: [
            TextField(
              controller: _name,
              maxLength: 32,
              decoration: const InputDecoration(
                labelText: 'Name',
                counterText: '',
              ),
              onChanged: (_) => setState(() {}),
            ),
            ConsoleGroup(
              title: 'What it does',
              children: [
                _choice(
                  label: 'Opens mix',
                  value: _mix,
                  options: [
                    for (final MapEntry(:key, :value) in mixes.entries)
                      (key, value.name),
                  ],
                  onChanged: (mix) => setState(() {
                    _mix = mix;
                    if (mixes[mix]?.sources.contains(_strip) != true) {
                      _strip = '';
                    }
                  }),
                ),
                _choice(
                  label: 'Selects channel',
                  value: _strip,
                  options: [
                    ('', 'None'),
                    for (final key in mixes[_mix]?.sources ?? const <String>{})
                      (key, names[key] ?? key),
                  ],
                  onChanged: (strip) => setState(() => _strip = strip),
                ),
              ],
            ),
            ConsoleSections(
              children: [
                Padding(
                  padding: AppDesign.panelPadding,
                  child: LayerStepEditor(
                    main: mixes['main']?.name ?? 'Main',
                    menu: _menu,
                    steps: _steps,
                    names: names,
                    onChanged: (steps) => setState(() => _steps = steps),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
      actions: consoleDialogActions(
        context,
        confirmLabel: 'Save',
        onConfirm: able ? () => Navigator.pop(context, next) : null,
      ),
    );
  }
}
