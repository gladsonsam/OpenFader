part of '../settings.dart';

class _ConnectionsDetail extends StatelessWidget {
  final SettingsStore store;
  final void Function(String) toast;
  final _SettingsConfirm confirm;

  const _ConnectionsDetail({
    required this.store,
    required this.toast,
    required this.confirm,
  });

  @override
  Widget build(BuildContext context) {
    final prefs = store.prefs;
    final recents = store.recents.items;
    return _Sections(
      children: [
        _Section(
          title: 'Connection behaviour',
          children: [
            _PrefRow(
              label: 'Find mixers automatically',
              trailing: _Toggle(
                label: 'Find mixers automatically',
                value: prefs.autoFind,
                onChanged: prefs.setAutoFind,
              ),
            ),
            _PrefRow(
              label: 'Reconnect to the last mixer',
              trailing: _Toggle(
                label: 'Reconnect to the last mixer',
                value: prefs.reconnectLast,
                onChanged: prefs.setReconnectLast,
              ),
            ),
            _PrefRow(
              label: 'Start on',
              trailing: _Select(
                label: 'Start on',
                value: prefs.startupDest,
                options: const [
                  ('connections', 'Connections'),
                  ('last', 'Last mixer'),
                ],
                onChanged: prefs.setStartupDest,
              ),
            ),
          ],
        ),
        if (recents.isNotEmpty)
          _Section(
            title: 'Saved mixers',
            children: [
              ConsoleSectionColumn(
                children: [
                  for (final r in recents)
                    _SavedMixerRow(
                      name: r.name.isEmpty ? r.addr : r.name,
                      addr: r.addr,
                      onForget: () => confirm(
                        title: 'Forget ${r.name.isEmpty ? r.addr : r.name}?',
                        body: 'Remove this saved address from this device. Your mixes will stay.',
                        action: 'Forget mixer',
                        onConfirm: () async {
                          await store.recents.forget(r.addr);
                          toast('Mixer forgotten');
                        },
                      ),
                    ),
                ],
              ),
            ],
          ),
        _Section(
          title: 'Available mixer types',
          children: [
            ConsoleSectionColumn(
              children: [
                for (final type in MixerType.values)
                  if (type != MixerType.automatic)
                    _PrefRow(
                      label: type.label,
                      trailing: const SizedBox.shrink(),
                    ),
              ],
            ),
          ],
        ),
      ],
    );
  }
}

class _SavedMixerRow extends StatelessWidget {
  final String name;
  final String addr;
  final FutureOr<void> Function() onForget;
  const _SavedMixerRow({
    required this.name,
    required this.addr,
    required this.onForget,
  });

  @override
  Widget build(BuildContext context) {
    return ConsolePreferenceRow(
      label: name,
      description: name == addr ? null : addr,
      inset: 0,
      trailing: _IconBtnInline(tooltip: 'Forget $name', onTap: onForget),
    );
  }
}
