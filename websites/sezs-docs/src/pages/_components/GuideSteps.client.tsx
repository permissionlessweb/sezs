'use client'

/**
 * One slide per step, with the step's captured screenshots centered underneath.
 *
 * The slides are static data passed from the generated MDX page; only the
 * carousel mechanics are client-side. No request is made at render time and
 * nothing is fetched from a server.
 */
import * as React from 'react'
import type { GuideStep } from './guide-types'
import {
  Carousel,
  CarouselContent,
  CarouselItem,
  CarouselNext,
  CarouselPrevious,
  type CarouselApi,
} from './Carousel.client'

export function GuideSteps({
  steps,
  guide,
}: {
  steps: GuideStep[]
  guide?: string
}) {
  const [api, setApi] = React.useState<CarouselApi>()
  const [current, setCurrent] = React.useState(0)
  const count = steps.length

  React.useEffect(() => {
    if (!api) return
    const update = () => setCurrent(api.selectedScrollSnap())
    update()
    api.on('select', update)
    api.on('reInit', update)
    return () => {
      api.off('select', update)
      api.off('reInit', update)
    }
  }, [api])

  if (!count) return null

  return (
    <div className="sezs-guide-steps">
      <Carousel
        setApi={setApi}
        opts={{ align: 'start', loop: false }}
        aria-label={guide ? `Step-by-step walkthrough for ${guide}` : 'Step-by-step walkthrough'}
      >
        <div className="sezs-guide-status">
          <span className="sezs-guide-kicker">Walkthrough</span>
          <span aria-live="polite">
            Step {current + 1} of {count}
          </span>
        </div>
        <div className="sezs-guide-progress" aria-hidden="true">
          <span style={{ width: `${((current + 1) / count) * 100}%` }} />
        </div>

        <CarouselContent>
          {steps.map((step, index) => (
            <CarouselItem key={step.id}>
              <article
                className="sezs-guide-step"
                aria-label={`Step ${index + 1} of ${count}`}
              >
                <h3>{step.title}</h3>
                {step.action ? (
                  <p className="sezs-guide-action">{step.action}</p>
                ) : null}
                {step.images.length > 0 ? (
                  <div className="sezs-guide-shots">
                    {step.images.map((image) => (
                      <figure className="sezs-guide-shot" key={image.src}>
                        <img
                          src={image.src}
                          alt={image.alt}
                          loading={index === 0 ? 'eager' : 'lazy'}
                        />
                        {image.label ? (
                          <figcaption>{image.label}</figcaption>
                        ) : null}
                      </figure>
                    ))}
                  </div>
                ) : (
                  <p className="sezs-guide-noscreen">
                    No in-app screenshot for this step.
                  </p>
                )}
              </article>
            </CarouselItem>
          ))}
        </CarouselContent>

        <div className="sezs-guide-nav">
          <CarouselPrevious />
          <div className="sezs-guide-dots" aria-label="Walkthrough steps">
            {steps.map((step, index) => (
              <button
                key={step.id}
                type="button"
                aria-label={`Go to step ${index + 1}: ${step.title}`}
                aria-current={index === current ? 'step' : undefined}
                className={index === current ? 'is-current' : undefined}
                onClick={() => api?.scrollTo(index)}
              />
            ))}
          </div>
          <CarouselNext />
        </div>
      </Carousel>
    </div>
  )
}
