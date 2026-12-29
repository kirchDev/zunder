import site from '../../../site.json';

export default defineAppConfig({
  duxt: {
    title: site.title,
    deployment: 'docs',
    locales: ['en-GB'],
    sources: [
      {
        path: 'docs',
        ...site.source,
        generated: [
          {
            type: 'setup',
            path: 'setup.json',
            label: 'Install',
            navigation: 'navigation'
          },
          {
            type: 'changelog',
            path: site.changelog,
            label: 'Releases',
            navigation: 'navigation'
          }
        ]
      }
    ],
    sourceOptions: { showRepo: false }
  }
});
