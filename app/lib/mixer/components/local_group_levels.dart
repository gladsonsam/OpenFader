part of 'local_group.dart';

class _GroupLevels extends StatefulWidget {
  final LocalGroupCapture capture;
  final LocalGroupReceipt? receipt;
  final bool busy;
  final void Function(LocalGroupCapture, int?) onApply;
  final ValueChanged<bool> finish;

  const _GroupLevels({
    super.key,
    required this.capture,
    required this.receipt,
    required this.busy,
    required this.onApply,
    required this.finish,
  });

  @override
  State<_GroupLevels> createState() => _GroupLevelsState();
}

class _GroupLevelsState extends State<_GroupLevels> {
  LocalGroupCapture get capture => widget.capture;
  int? choice;
  late bool mute = capture.moves.isEmpty && capture.canMute;
  bool dragging = false;
  late final zero = capture.moves.where((v) => v.offsetDb < 0).length;

  int? _choice(int index) => index == zero
      ? null
      : index > zero
      ? index - 1
      : index;
  String _amount(int? index) {
    if (index == null) return '0 dB';
    final db = capture.moves[index].offsetDb;
    return '${db < 0 ? '−' : '+'}${db.abs().toStringAsFixed(2)} dB';
  }

  // The only selectable positions are provider choices plus neutral.
  // Dragging and releasing only change the preview.
  Widget _adjust(ConsolePalette colors) {
    final selected = choice;
    final position = selected == null
        ? zero
        : selected >= zero
        ? selected + 1
        : selected;
    final enabled = !dragging && (mute || selected != null);
    final count = capture.members.where((m) => !m.muted).length;
    final label = mute
        ? (count == 1 ? 'Mute 1 input' : 'Mute $count inputs')
        : selected == null
        ? 'Move inputs'
        : 'Move inputs ${_amount(selected)}';
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        if (capture.moves.isNotEmpty)
          ConsoleSections(
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                  vertical: AppDesign.spaceXs,
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    ConsoleSlider(
                      headed: true,
                      label: 'Level',
                      semanticLabel:
                          'Shows the new levels first',
                      text: _amount(selected),
                      format: (v) => _amount(_choice(v.round())),
                      value: position.toDouble(),
                      min: 0,
                      max: capture.moves.length.toDouble(),
                      increment: 1 / capture.moves.length,
                      fillFromStart: true,
                      resetValue: zero.toDouble(),
                      onChanged: (v) => setState(() {
                        dragging = true;
                        mute = false;
                        choice = _choice(v.round());
                      }),
                      onChangeEnd: (_) => setState(() => dragging = false),
                    ),
                    if (capture.canMute)
                      ConsoleSwitchRow(
                        label: 'Mute in all mixes',
                        semanticLabel: 'Shows the inputs first',
                        value: mute,
                        onChanged: dragging
                            ? null
                            : (on) => setState(() {
                                mute = on;
                                choice = null;
                              }),
                      ),
                  ],
                ),
              ),
            ],
          ),
        ConsoleKey(
          key: ValueKey((capture, mute, selected)),
          label: label,
          expand: true,
          on: enabled && !mute,
          tone: ConsoleKeyTone.accent,
          foreground: enabled && mute ? colors.readable(colors.mute) : null,
          onPressed: !enabled
              ? null
              : () {
                  if (!widget.busy && !dragging && choice == selected && (mute || selected != null)) {
                    widget.onApply(capture, selected);
                  }
                },
        ),
      ],
    );
  }

  Widget _member(int index, ConsolePalette colors) {
    final row = capture.members[index], verified = widget.receipt?.members[index];
    final to = verified?.fader ?? (choice == null ? row.fader : capture.moves[choice!].levels[index]);
    final muted = verified?.muted ?? (mute || row.muted);
    final moved = to != row.fader;
    final newlyMuted = muted && !row.muted;
    final accent = newlyMuted
        ? colors.readable(colors.mute)
        : moved
        ? colors.accent
        : colors.text;
    final title = capture.menu.label(
      row.key,
      observed: {row.key: row.name.trim().isEmpty || sameStripName(row.name, row.key) ? row.source : row.name},
    );
    return Semantics(
      label: '$title, ${row.source}${row.muted ? ', muted' : ''}',
      child: Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: AppDesign.spaceMd,
          vertical: AppDesign.spaceSm,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              children: [
                if (capture.menu.pair(row.key) != null)
                  Padding(
                    padding: const EdgeInsets.only(right: AppDesign.spaceXs),
                    child: Icon(Icons.link, size: AppDesign.removeIconSize, color: colors.accent, semanticLabel: 'Linked'),
                  ),
                if (row.muted)
                  Padding(
                    padding: const EdgeInsets.only(right: AppDesign.spaceXs),
                    child: Icon(Icons.volume_off_outlined, size: AppDesign.removeIconSize, color: colors.readable(colors.mute)),
                  ),
                Expanded(
                  flex: moved ? 2 : 3,
                  child: ExcludeSemantics(
                    child: Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: mixerType(context, 14),
                    ),
                  ),
                ),
                const SizedBox(width: AppDesign.spaceSm),
                Flexible(
                  flex: moved ? 3 : 2,
                  child: Align(
                    alignment: Alignment.centerRight,
                    child: FittedBox(
                      fit: BoxFit.scaleDown,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            row.fader.label,
                            style: mixerType(
                              context,
                              13,
                              color: moved || newlyMuted ? colors.mutedText : colors.text,
                            ),
                          ),
                          if (moved || newlyMuted) ...[
                            Padding(
                              padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
                              child: Icon(
                                Icons.arrow_forward,
                                size: AppDesign.removeIconSize,
                                color: colors.mutedText,
                                semanticLabel: 'to',
                              ),
                            ),
                            if (newlyMuted)
                              Icon(Icons.volume_off, size: AppDesign.removeIconSize, color: accent, semanticLabel: 'Muted')
                            else
                              Text(
                                to.label,
                                style: mixerType(context, 14, weight: FontWeight.w600, color: accent),
                              ),
                          ],
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ),
            const SizedBox(height: AppDesign.spaceSm),
            SizedBox(
              height: 5,
              child: LayoutBuilder(
                builder: (context, bounds) {
                  final width = bounds.maxWidth;
                  final before = row.fader.value * width, after = to.value * width;
                  return Stack(
                    children: [
                      Positioned.fill(child: ColoredBox(color: colors.control)),
                      Positioned(
                        left: 0,
                        top: 0,
                        bottom: 0,
                        width: after,
                        child: ColoredBox(color: muted ? colors.mutedText : colors.accent),
                      ),
                      if (moved)
                        Positioned(
                          left: math.min(before, after),
                          width: (after - before).abs(),
                          top: 0,
                          bottom: 0,
                          child: ColoredBox(color: after < before ? colors.amber : colors.accent),
                        ),
                      if (moved)
                        Positioned(
                          left: (before - 1).clamp(0.0, math.max(0.0, width - 2)),
                          top: 0,
                          bottom: 0,
                          width: 2,
                          child: ColoredBox(color: colors.text),
                        ),
                    ],
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = ConsolePalette.of(context), receipt = widget.receipt;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: [
        ConsolePanelList(
          itemCount: capture.members.length,
          itemBuilder: (_, index) => _member(index, colors),
        ),
        if (!widget.busy)
          if (receipt == null)
            _adjust(colors)
          else
            ConsoleKeys(
              children: [
                ConsoleKey(
                  expand: true,
                  label: 'Restore',
                  icon: Icons.undo,
                  onPressed: () => widget.finish(true),
                ),
                ConsoleKey(
                  expand: true,
                  label: 'Keep',
                  icon: Icons.check,
                  onPressed: () => widget.finish(false),
                ),
              ],
            ),
      ],
    );
  }
}
