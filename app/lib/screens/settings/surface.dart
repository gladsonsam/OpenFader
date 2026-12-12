part of '../settings.dart';

class _SurfaceSection extends StatelessWidget {
  final SettingsStore store;
  final ValueChanged<String> toast;
  const _SurfaceSection({required this.store, required this.toast});

  @override
  Widget build(BuildContext context) {
    final prefs = store.prefs;
    final scope = store.mixerScope;
    if (!store.mixerConnected) {
      return const _Section(
        title: 'Mixer layout',
        children: [
          Padding(
            padding: AppDesign.panelPadding,
            child: Text('Open a mixer to customise its layout.'),
          ),
        ],
      );
    }
    final layout = prefs.surface(scope);
    final saved = prefs.savedSurfaces(scope);
    final channels = {for (final c in store.layerChannelOptions) c.key: c.name};
    final available = channels.keys.where((key) => !layout.pins.contains(key));
    void checkScope() {
      if (!store.mixerConnected || store.mixerScope != scope) {
        throw StateError('Mixer changed. Reopen layout settings.');
      }
    }

    Future<void> apply(SurfaceLayout next) async {
      checkScope();
      await prefs.setSurface(scope, next);
    }

    Widget toggle(
      String label,
      bool value,
      SurfaceLayout Function(bool) change,
    ) => _PrefRow(
      label: label,
      trailing: _Toggle(
        label: label,
        value: value,
        onChanged: (v) => apply(change(v)),
      ),
    );
    Future<void> save() async {
      final name = await showConsoleTextInput(
        context,
        title: 'Save layout',
        fieldLabel: 'Layout name',
        confirmLabel: 'Save',
        maxLength: 36,
        validate: (v) {
          if (v.trim().isEmpty) return 'Enter a name.';
          if (saved.any(
            (s) => s.name.toLowerCase() == v.trim().toLowerCase(),
          )) {
            return 'Choose a different name.';
          }
          return null;
        },
      );
      if (name == null) return;
      checkScope();
      await prefs.saveSurfaces(scope, [
        ...saved,
        SavedSurface(name.trim(), layout, prefs.stripLayout),
      ]);
      toast('Layout saved');
    }

    return _Section(
      title: 'Mixer layout',
      children: [
        _PrefRow(
          label: 'Strip width',
          trailing: _Select(
            label: 'Strip width',
            value: '${layout.width}',
            options: [
              for (final width in SurfaceLayout.widths)
                ('$width', width == 0 ? 'Auto' : '$width px'),
            ],
            onChanged: (v) => apply(layout.copyWith(width: int.parse(v))),
          ),
        ),
        toggle(
          'Master on left',
          layout.masterLeft,
          (v) => layout.copyWith(masterLeft: v),
        ),
        toggle(
          'Sidebar on left',
          layout.railLeft,
          (v) => layout.copyWith(railLeft: v),
        ),
        toggle('Mute groups', layout.groups, (v) => layout.copyWith(groups: v)),
        toggle(
          'Output filters',
          layout.filters,
          (v) => layout.copyWith(filters: v),
        ),
        toggle(
          'Custom layers first',
          layout.layersFirst,
          (v) => layout.copyWith(layersFirst: v),
        ),
        _PrefRow(
          label: 'Pinned channels',
          desc: 'Stay visible across banks while space allows.',
          trailing: Builder(
            builder: (anchor) => ConsoleButton(
              label: 'Pin',
              icon: Icons.push_pin_outlined,
              onPressed: available.isEmpty
                  ? null
                  : () => _runSettingsAction(context, () async {
                      final key = await showAnchoredMenu<String>(anchor, [
                        for (final k in available)
                          PopupMenuItem(
                            value: k,
                            child: Text(
                              '${channels[k]} · $k',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                      ]);
                      if (key == null ||
                          !store.layerChannelOptions.any((c) => c.key == key)) {
                        return;
                      }
                      await apply(layout.copyWith(pins: [...layout.pins, key]));
                    }),
            ),
          ),
        ),
        for (final (index, key) in layout.pins.indexed)
          _PrefRow(
            label: channels[key] ?? 'Unavailable',
            desc: key,
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (index > 0)
                  _IconBtnInline(
                    tooltip: 'Move up',
                    icon: Icons.arrow_upward,
                    onTap: () {
                      final pins = [...layout.pins]
                        ..removeAt(index)
                        ..insert(index - 1, key);
                      return apply(layout.copyWith(pins: pins));
                    },
                  ),
                _IconBtnInline(
                  tooltip: 'Unpin',
                  icon: Icons.push_pin,
                  onTap: () => apply(
                    layout.copyWith(pins: [...layout.pins]..remove(key)),
                  ),
                ),
              ],
            ),
          ),
        _PrefRow(
          label: 'Saved layouts',
          desc: 'Save strip settings, pins and sidebar for this mixer. Strip settings apply across this device.',
          trailing: ConsoleButton(
            label: 'Save',
            icon: Icons.add,
            onPressed: () => _runSettingsAction(context, save),
          ),
        ),
        for (final item in saved)
          _PrefRow(
            label: item.name,
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                ConsoleButton(
                  label: 'Use',
                  onPressed: () => _runSettingsAction(context, () async {
                    await apply(item.surface);
                    checkScope();
                    await prefs.setStripLayout(item.strip);
                    toast('Layout applied');
                  }),
                ),
                _IconBtnInline(
                  tooltip: 'Delete layout',
                  icon: Icons.delete_outline,
                  onTap: () async {
                    if (!await showConsoleConfirmation(
                      context,
                      title: 'Delete layout?',
                      message: item.name,
                      confirmLabel: 'Delete',
                      danger: true,
                    )) {
                      return;
                    }
                    checkScope();
                    await prefs.saveSurfaces(scope, [...saved]..remove(item));
                  },
                ),
              ],
            ),
          ),
        _ActionRow(
          label: 'Reset mixer layout',
          onTap: () async {
            if (!await showConsoleConfirmation(
              context,
              title: 'Reset mixer layout?',
              message: 'Reset pins, width and sidebar for this mixer. Keep saved layouts and strip settings.',
              confirmLabel: 'Reset',
            )) {
              return;
            }
            await apply(const SurfaceLayout());
          },
        ),
      ],
    );
  }
}
