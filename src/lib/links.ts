const repository = "https://github.com/eliasthecactus/mountli";
const documentation = "https://eliasthecactus.github.io/mountli";

export const links = {
  documentation: `${documentation}/`,
  roadmap: `${documentation}/project/roadmap`,
  /** How to register an app of your own, for each service. */
  ownApp: (service: string) => `${documentation}/storage/cloud-accounts#${service}`,
  repository,
  issues: `${repository}/issues`,
};
